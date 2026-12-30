//! Prototype 10–15 station regional Level II mosaic (`docs/develop/level2-mosaic.md`).
//!
//! Fetches the newest live lowest sweep from nearby NEXRAD stations, composites them onto a
//! regular lat/lon grid, measures overlap/seam differences and age, writes `mosaic.png` +
//! `mosaic-report.json`, and optionally compares against the latest MRMS reflectivity grid.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use clap::{Args, ValueEnum};
use futures_util::stream::{self, StreamExt};
use radar_geo::GridGeo;
use radar_grib::mrms as gmrms;
use radar_grib::s3::S3Client;
use radar_tiler::png::IndexedTileEncoder;
use serde::Serialize;

use crate::catalogue::{Catalogue, distance_m};
use crate::feed::Feed;
use crate::health::Health;
use crate::polar::{Gate, MAX_GROUND_RANGE_M, PolarSweep, reflectivity_model};

const DEFAULT_MRMS_BASE: &str = "https://noaa-mrms-pds.s3.amazonaws.com";
const MRMS_PREFIX: &str = "CONUS/MergedBaseReflectivityQC_00.50";
const FETCH_CONCURRENCY: usize = 6;
const STATION_TIMEOUT: Duration = Duration::from_secs(25);
const SEAM_MIN_DBZ: f32 = 5.0;

/// How overlapping station echoes are merged in one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CompositeMode {
    Max,
    Nearest,
}

/// CLI arguments for `radar level2-mosaic`.
#[derive(Args)]
pub struct MosaicArgs {
    #[arg(long, default_value_t = 42.893889)]
    pub lat: f64,
    #[arg(long, default_value_t = -85.544889, allow_hyphen_values = true)]
    pub lon: f64,
    #[arg(long, default_value_t = 12)]
    pub count: usize,
    /// Optional comma-separated ICAO station list overriding `--lat`/`--lon`/`--count`.
    #[arg(long)]
    pub stations: Option<String>,
    #[arg(long, value_enum, default_value_t = CompositeMode::Max)]
    pub mode: CompositeMode,
    #[arg(long, default_value_t = 2.0)]
    pub res_km: f64,
    #[arg(long)]
    pub out: PathBuf,
    #[arg(long)]
    pub compare_mrms: bool,
    #[arg(long, default_value = DEFAULT_MRMS_BASE)]
    pub mrms_base_url: String,
}

/// Regular north-up lat/lon grid geometry for the mosaic.
#[derive(Debug, Clone, Serialize)]
pub struct MosaicGridSpec {
    pub lat_min: f64,
    pub lat_max: f64,
    pub lon_min: f64,
    pub lon_max: f64,
    pub res_km: f64,
    pub width: usize,
    pub height: usize,
}

impl MosaicGridSpec {
    /// Build a bounded grid around the station sites plus `MAX_GROUND_RANGE_M`.
    pub fn from_sweeps(sweeps: &[StationSweep], res_km: f64) -> Result<Self> {
        ensure!(
            !sweeps.is_empty() && (0.5..=10.0).contains(&res_km),
            "invalid mosaic grid spec"
        );
        let mut lat_min = f64::INFINITY;
        let mut lat_max = f64::NEG_INFINITY;
        let mut lon_min = f64::INFINITY;
        let mut lon_max = f64::NEG_INFINITY;
        let pad_lat = MAX_GROUND_RANGE_M / 111_320.0;
        for s in sweeps {
            let (lat, lon) = s.polar.site();
            let pad_lon = MAX_GROUND_RANGE_M / (111_320.0 * lat.to_radians().cos().abs().max(0.2));
            lat_min = lat_min.min(lat - pad_lat);
            lat_max = lat_max.max(lat + pad_lat);
            lon_min = lon_min.min(lon - pad_lon);
            lon_max = lon_max.max(lon + pad_lon);
        }
        let mid_lat = 0.5 * (lat_min + lat_max);
        let dlat = res_km / 111.32;
        let dlon = res_km / (111.32 * mid_lat.to_radians().cos().abs().max(0.2));
        let height = (((lat_max - lat_min) / dlat).ceil() as usize + 1).clamp(2, 2048);
        let width = (((lon_max - lon_min) / dlon).ceil() as usize + 1).clamp(2, 2048);
        Ok(Self {
            lat_min,
            lat_max,
            lon_min,
            lon_max,
            res_km,
            width,
            height,
        })
    }

    pub fn lat_at(&self, row: usize) -> f64 {
        if self.height <= 1 {
            return self.lat_max;
        }
        self.lat_max - (self.lat_max - self.lat_min) * row as f64 / (self.height - 1) as f64
    }

    pub fn lon_at(&self, col: usize) -> f64 {
        if self.width <= 1 {
            return self.lon_min;
        }
        self.lon_min + (self.lon_max - self.lon_min) * col as f64 / (self.width - 1) as f64
    }
}

/// One station's decoded lowest sweep with metadata.
pub struct StationSweep {
    pub station: String,
    pub polar: PolarSweep,
    pub scan_end: DateTime<Utc>,
    pub missing_deg: f64,
    pub age_s: f64,
}

/// Per-station freshness row in the JSON report.
#[derive(Debug, Clone, Serialize)]
pub struct StationReport {
    pub station: String,
    pub scan_end: DateTime<Utc>,
    pub age_s: f64,
    pub missing_deg: f64,
}

/// Optional comparison against the newest MRMS reflectivity grid.
#[derive(Debug, Clone, Serialize)]
pub struct MrmsComparison {
    pub mrms_valid_time: DateTime<Utc>,
    pub mrms_age_s: f64,
    pub age_saved_s: Option<f64>,
    pub csi_20dbz: Option<f64>,
    pub pod_20dbz: Option<f64>,
    pub far_20dbz: Option<f64>,
    pub bias_20dbz: Option<f64>,
    pub csi_35dbz: Option<f64>,
    pub pod_35dbz: Option<f64>,
    pub far_35dbz: Option<f64>,
    pub bias_35dbz: Option<f64>,
}

/// Summary report written to `mosaic-report.json`.
#[derive(Debug, Clone, Serialize)]
pub struct MosaicReport {
    pub generated_at: DateTime<Utc>,
    pub mode: CompositeMode,
    pub grid: MosaicGridSpec,
    pub stations_requested: usize,
    pub stations_succeeded: usize,
    pub stations_failed: Vec<String>,
    pub covered_fraction: f64,
    pub overlap_fraction: f64,
    pub seam_cells: usize,
    pub seam_mae_dbz: Option<f64>,
    pub seam_p95_dbz: Option<f64>,
    pub p50_age_s: Option<f64>,
    pub p95_age_s: Option<f64>,
    pub max_age_s: Option<f64>,
    pub stations: Vec<StationReport>,
    pub mrms_comparison: Option<MrmsComparison>,
}

/// Composited mosaic output buffers and summary statistics.
pub struct MosaicResult {
    pub grid: MosaicGridSpec,
    /// Row-major north-up reflectivity in dBZ (`NaN` where uncovered or clear).
    pub dbz: Vec<f32>,
    pub overlap_count: Vec<u16>,
    pub png: Vec<u8>,
    pub report: MosaicReport,
}

fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    Some(sorted[idx.min(sorted.len() - 1)])
}

/// Composite station sweeps onto `spec` and render a classic-palette preview PNG.
pub fn build_mosaic(
    sweeps: &[StationSweep],
    spec: &MosaicGridSpec,
    mode: CompositeMode,
    stations_requested: usize,
    stations_failed: Vec<String>,
) -> Result<MosaicResult> {
    let total = spec.width * spec.height;
    let mut dbz = vec![f32::NAN; total];
    let mut overlap_count = vec![0u16; total];
    let mut covered_cells = 0usize;
    let mut overlap_cells = 0usize;
    let mut seam_diffs = Vec::new();
    let mut hits: Vec<(f32, f64)> = Vec::with_capacity(sweeps.len());

    for row in 0..spec.height {
        let lat = spec.lat_at(row);
        for col in 0..spec.width {
            let lon = spec.lon_at(col);
            let idx = row * spec.width + col;
            hits.clear();
            let mut count = 0u16;
            for s in sweeps {
                let (gate, dist) = s.polar.sample_with_distance(lat, lon);
                if let Some(d) = dist {
                    count += 1;
                    if let Gate::Dbz(v) = gate
                        && v.is_finite()
                    {
                        hits.push((v, d));
                    }
                }
            }
            overlap_count[idx] = count;
            if count > 0 {
                covered_cells += 1;
            }
            if count >= 2 {
                overlap_cells += 1;
            }
            if hits.is_empty() {
                continue;
            }
            let merged = match mode {
                CompositeMode::Max => hits
                    .iter()
                    .map(|(v, _)| *v)
                    .fold(f32::NEG_INFINITY, f32::max),
                CompositeMode::Nearest => hits
                    .iter()
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(v, _)| *v)
                    .unwrap_or(f32::NAN),
            };
            dbz[idx] = merged;
            if hits.len() >= 2 && hits.iter().any(|(v, _)| *v >= SEAM_MIN_DBZ) {
                let mut max_diff = 0.0f64;
                for i in 0..hits.len() {
                    for j in (i + 1)..hits.len() {
                        max_diff = max_diff.max(f64::from((hits[i].0 - hits[j].0).abs()));
                    }
                }
                seam_diffs.push(max_diff);
            }
        }
    }

    seam_diffs.sort_by(f64::total_cmp);
    let seam_mae_dbz =
        (!seam_diffs.is_empty()).then(|| seam_diffs.iter().sum::<f64>() / seam_diffs.len() as f64);
    let seam_p95_dbz = percentile(&seam_diffs, 0.95);

    let mut ages: Vec<f64> = sweeps.iter().map(|s| s.age_s).collect();
    ages.sort_by(f64::total_cmp);
    let stations = sweeps
        .iter()
        .map(|s| StationReport {
            station: s.station.clone(),
            scan_end: s.scan_end,
            age_s: s.age_s,
            missing_deg: s.missing_deg,
        })
        .collect();

    let png = encode_classic_png(&dbz, spec.width, spec.height)?;
    let report = MosaicReport {
        generated_at: Utc::now(),
        mode,
        grid: spec.clone(),
        stations_requested,
        stations_succeeded: sweeps.len(),
        stations_failed,
        covered_fraction: covered_cells as f64 / total.max(1) as f64,
        overlap_fraction: overlap_cells as f64 / total.max(1) as f64,
        seam_cells: seam_diffs.len(),
        seam_mae_dbz,
        seam_p95_dbz,
        p50_age_s: percentile(&ages, 0.50),
        p95_age_s: percentile(&ages, 0.95),
        max_age_s: ages.last().copied(),
        stations,
        mrms_comparison: None,
    };
    Ok(MosaicResult {
        grid: spec.clone(),
        dbz,
        overlap_count,
        png,
        report,
    })
}

fn encode_classic_png(dbz: &[f32], width: usize, height: usize) -> Result<Vec<u8>> {
    let model = reflectivity_model()?;
    let lut = model
        .lut("classic")
        .ok_or_else(|| anyhow::anyhow!("classic palette missing"))?;
    let mut classes = vec![0u8; width * height];
    model.classify_f32_into(dbz, &mut classes)?;
    let depth = radar_tiler::png::bit_depth_for_entries(lut.rgba().len());
    let mut encoder = IndexedTileEncoder::new(6);
    let mut tail = Vec::new();
    encoder.encode_tail(&classes, width, height, depth, &mut tail)?;
    let mut png = Vec::with_capacity(tail.len() + lut.plte().len() + lut.trns().len() + 128);
    png.extend_from_slice(&radar_tiler::png::header_bytes(
        width as u32,
        height as u32,
        depth,
    ));
    radar_tiler::png::append_palette_chunks(&mut png, lut.plte(), lut.trns());
    png.extend_from_slice(&tail);
    Ok(png)
}

fn select_stations(args: &MosaicArgs) -> Result<Vec<String>> {
    let catalogue = Catalogue::snapshot()?;
    if let Some(raw) = &args.stations {
        let ids: Vec<String> = raw
            .split(',')
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .collect();
        ensure!(
            (2..=25).contains(&ids.len()),
            "--stations must list 2..=25 IDs"
        );
        for id in &ids {
            ensure!(catalogue.sites.contains_key(id), "unknown station {id}");
        }
        return Ok(ids);
    }
    ensure!(
        (2..=25).contains(&args.count),
        "--count must be in 2..=25, got {}",
        args.count
    );
    let mut sites: Vec<_> = catalogue
        .sites
        .values()
        .map(|s| (distance_m(args.lat, args.lon, s.lat, s.lon), s.id.clone()))
        .collect();
    sites.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    Ok(sites
        .into_iter()
        .take(args.count)
        .map(|(_, id)| id)
        .collect())
}

async fn fetch_station_sweep(
    feed: &Feed,
    station: &str,
    now: DateTime<Utc>,
) -> Result<StationSweep> {
    let mut health = Health::default();
    let archives = feed.archive_candidates(station, now).await?;
    let latest = archives.first().context("no archive volume")?;
    let header = feed.archive_header(latest).await?;
    let volume = nexrad_data::volume::File::new(header)
        .header()
        .context("bad archive header")?
        .extension_number()
        .context("missing volume number")?
        .parse::<u16>()?;
    let groups = feed.live_groups(station, volume).await?;
    let mut acquired = None;
    for group in groups {
        if let Ok(a) = feed.chunks(station, &group, &mut health, None).await {
            acquired = Some(a);
            break;
        }
    }
    let mut acq = match acquired {
        Some(a) => a,
        None => feed.archive(station, latest, &mut health).await?,
    };
    acq.sweeps.sort_by_key(|s| s.sweep.scan_end);
    let best = acq.sweeps.pop().context("no low sweep decoded")?;
    let missing_deg = crate::clocks::missing_degrees(&best.sweep.missing_sectors_deg);
    let polar = PolarSweep::from_sweep(&best.sweep, station)?;
    let age_s = (now - best.sweep.scan_end).num_milliseconds().max(0) as f64 / 1000.0;
    Ok(StationSweep {
        station: station.to_owned(),
        polar,
        scan_end: best.sweep.scan_end,
        missing_deg,
        age_s,
    })
}

fn score_threshold(
    mosaic: &[f32],
    mrms: &[f32],
    overlap: &[u16],
    thr: f32,
) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
    let (mut h, mut m, mut f) = (0u64, 0u64, 0u64);
    for ((&a, &b), &cov) in mosaic.iter().zip(mrms).zip(overlap) {
        if cov == 0 || !b.is_finite() || b <= -100.0 {
            continue;
        }
        let ae = a.is_finite() && a >= thr;
        let be = b >= thr;
        match (ae, be) {
            (true, true) => h += 1,
            (false, true) => m += 1,
            (true, false) => f += 1,
            (false, false) => {}
        }
    }
    let div = |num: u64, den: u64| (den > 0).then(|| num as f64 / den as f64);
    let bias = (h + m > 0).then(|| (h + f) as f64 / (h + m) as f64);
    (div(h, h + m + f), div(h, h + m), div(f, h + f), bias)
}

async fn compare_with_mrms(
    base_url: &str,
    result: &MosaicResult,
    now: DateTime<Utc>,
) -> Result<MrmsComparison> {
    let s3 = S3Client::new(radar_grib::http::client()?, base_url.to_string());
    let keys = gmrms::list_keys_between(&s3, MRMS_PREFIX, now - chrono::Duration::minutes(20), now)
        .await?;
    let latest = keys
        .into_iter()
        .filter_map(|k| gmrms::key_time(&k).ok().map(|t| (t, k)))
        .max_by_key(|(t, _)| *t)
        .context("no recent MRMS reflectivity object")?;
    let (_, gz) = gmrms::fetch_gz(&s3, &latest.1).await?;
    let grid = gmrms::decode_gz(&gz)?;
    let GridGeo::Regular { lats, lons } = &grid.geo else {
        bail!("expected regular MRMS lat/lon grid");
    };
    let (mw, mh) = (grid.width, grid.height);
    let lat_desc = lats.len() > 1 && lats[0] > lats[lats.len() - 1];
    let (lat0, lat1) = (lats[0], lats[lats.len() - 1]);
    let lon_norm = |l: f64| if l > 180.0 { l - 360.0 } else { l };
    let (lon0, lon1) = (lon_norm(lons[0]), lon_norm(lons[lons.len() - 1]));

    let mut sampled = vec![f32::NAN; result.grid.width * result.grid.height];
    for row in 0..result.grid.height {
        let lat = result.grid.lat_at(row);
        let r = if lat_desc {
            ((lat0 - lat) / (lat0 - lat1).max(1e-9) * (mh - 1) as f64).round()
        } else {
            ((lat - lat0) / (lat1 - lat0).max(1e-9) * (mh - 1) as f64).round()
        };
        if r < 0.0 || r >= mh as f64 {
            continue;
        }
        let r = r as usize;
        for col in 0..result.grid.width {
            let lon = result.grid.lon_at(col);
            let c = ((lon - lon0) / (lon1 - lon0).max(1e-9) * (mw - 1) as f64).round();
            if c < 0.0 || c >= mw as f64 {
                continue;
            }
            sampled[row * result.grid.width + col] = grid.values[r * mw + c as usize];
        }
    }
    let mrms_age_s = (now - latest.0).num_milliseconds().max(0) as f64 / 1000.0;
    let age_saved_s = result.report.p50_age_s.map(|p50| mrms_age_s - p50);
    let (csi_20dbz, pod_20dbz, far_20dbz, bias_20dbz) =
        score_threshold(&result.dbz, &sampled, &result.overlap_count, 20.0);
    let (csi_35dbz, pod_35dbz, far_35dbz, bias_35dbz) =
        score_threshold(&result.dbz, &sampled, &result.overlap_count, 35.0);
    Ok(MrmsComparison {
        mrms_valid_time: latest.0,
        mrms_age_s,
        age_saved_s,
        csi_20dbz,
        pod_20dbz,
        far_20dbz,
        bias_20dbz,
        csi_35dbz,
        pod_35dbz,
        far_35dbz,
        bias_35dbz,
    })
}

/// Run `radar level2-mosaic`.
pub async fn run(args: MosaicArgs) -> Result<()> {
    let stations = select_stations(&args)?;
    let requested = stations.len();
    let feed = Arc::new(Feed::new()?);
    let now = Utc::now();
    let results: Vec<(String, Result<StationSweep>)> = stream::iter(stations)
        .map(|station| {
            let feed = Arc::clone(&feed);
            async move {
                let res = tokio::time::timeout(
                    STATION_TIMEOUT,
                    fetch_station_sweep(&feed, &station, now),
                )
                .await
                .map_err(|_| anyhow::anyhow!("station fetch timeout"))
                .and_then(|r| r);
                (station, res)
            }
        })
        .buffer_unordered(FETCH_CONCURRENCY)
        .collect()
        .await;

    let mut sweeps = Vec::new();
    let mut failed = Vec::new();
    for (station, res) in results {
        match res {
            Ok(s) => sweeps.push(s),
            Err(e) => {
                eprintln!("level2_mosaic_station_failed station={station} err={e:#}");
                failed.push(station);
            }
        }
    }
    failed.sort();
    ensure!(!sweeps.is_empty(), "all station fetches failed");
    sweeps.sort_by(|a, b| a.station.cmp(&b.station));

    let spec = MosaicGridSpec::from_sweeps(&sweeps, args.res_km)?;
    let mut result = build_mosaic(&sweeps, &spec, args.mode, requested, failed)?;
    if args.compare_mrms {
        result.report.mrms_comparison =
            Some(compare_with_mrms(&args.mrms_base_url, &result, Utc::now()).await?);
    }

    fs::create_dir_all(&args.out).with_context(|| format!("creating {}", args.out.display()))?;
    fs::write(args.out.join("mosaic.png"), &result.png)?;
    fs::write(
        args.out.join("mosaic-report.json"),
        serde_json::to_string_pretty(&result.report)? + "\n",
    )?;
    println!(
        "mosaic: {}/{} stations, {}x{} grid, overlap={:.1}%, p50_age={:?}s, seam_mae={:?} dBZ -> {}",
        result.report.stations_succeeded,
        result.report.stations_requested,
        result.grid.width,
        result.grid.height,
        result.report.overlap_fraction * 100.0,
        result.report.p50_age_s,
        result.report.seam_mae_dbz,
        args.out.display()
    );
    Ok(())
}
