//! Offline storm-replay verification and benchmark harness (`docs/develop/nowcast-eval.md`).
//!
//! Evaluates S-PROG, persistence, and pure semi-Lagrangian advection on historical MRMS storm
//! windows with explicit `dev` and `holdout` splits across 10–90 minute leads.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Duration, Utc};
use clap::{Args, Subcommand, ValueEnum};
use radar_core::grid_dump::{self, GridConfig, GridInput};
use radar_core::time::isoformat_utc;
use radar_geo::GridGeo;
use radar_grib::mrms as gmrms;
use radar_grib::s3::S3Client;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::advection::{Displacement, advect_segment, warp};
use crate::config::MIN_INPUT_FRAMES;
use crate::field::Field2;
use crate::inputs;
use crate::motion::{MotionParams, estimate_motion};
use crate::select::{input_interval_min, select_input_grids};
use crate::skill::{self, Counts, UNKNOWN_BELOW};
use crate::sprog::{SprogParams, forecast};

const MRMS_PREFIX: &str = "CONUS/MergedBaseReflectivityQC_00.50";
const DEFAULT_MRMS_BASE: &str = "https://noaa-mrms-pds.s3.amazonaws.com";
const THRESHOLDS_DBZ: [f64; 3] = [20.0, 35.0, 45.0];
const FSS_RADII_KM: [f64; 2] = [10.0, 30.0];
const GRID_LAYER: &str = "frames";
const CASE_FILE: &str = "case.json";
const INPUT_FRAMES: usize = 4;
const INPUT_STEP_MIN: f64 = 5.0;
const MAX_INPUT_GAP_MIN: f64 = 15.0;
const MOTION_STRIDE: usize = 2;

/// Dataset split tag separating tuning storms from final unseen storms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Split {
    Dev,
    Holdout,
}

impl Split {
    fn as_str(self) -> &'static str {
        match self {
            Split::Dev => "dev",
            Split::Holdout => "holdout",
        }
    }
}

/// CLI filter for which split to process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SplitFilter {
    All,
    Dev,
    Holdout,
}

impl SplitFilter {
    fn matches(self, split: Split) -> bool {
        match self {
            SplitFilter::All => true,
            SplitFilter::Dev => split == Split::Dev,
            SplitFilter::Holdout => split == Split::Holdout,
        }
    }
}

/// One historical storm window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StormCase {
    pub id: String,
    pub title: String,
    pub split: Split,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub anchor: DateTime<Utc>,
    /// `[lat_min, lon_min, lat_max, lon_max]` in degrees.
    pub bbox: [f64; 4],
}

impl StormCase {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_empty()
                && self
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "invalid case id {:?}",
            self.id
        );
        ensure!(
            self.start < self.anchor && self.anchor < self.end,
            "{}: require start < anchor < end",
            self.id
        );
        let [lat_min, lon_min, lat_max, lon_max] = self.bbox;
        ensure!(
            lat_min < lat_max
                && lon_min < lon_max
                && (-85.0..=85.0).contains(&lat_min)
                && (-85.0..=85.0).contains(&lat_max)
                && (-180.0..=180.0).contains(&lon_min)
                && (-180.0..=180.0).contains(&lon_max),
            "{}: invalid bbox {:?}",
            self.id,
            self.bbox
        );
        Ok(())
    }
}

/// JSON storm catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StormCatalog {
    pub schema_version: u32,
    pub cases: Vec<StormCase>,
}

/// CLI arguments for `radar nowcast-eval`.
#[derive(Args)]
pub struct EvalArgs {
    #[command(subcommand)]
    pub cmd: EvalCmd,
}

#[derive(Subcommand)]
pub enum EvalCmd {
    /// Download and crop MRMS reflectivity windows listed in a storm catalog.
    Fetch {
        #[arg(long)]
        catalog: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_enum, default_value_t = SplitFilter::All)]
        split: SplitFilter,
        #[arg(long)]
        max_cases: Option<usize>,
        #[arg(long, default_value_t = 5)]
        step_min: i64,
        #[arg(long, default_value = DEFAULT_MRMS_BASE)]
        base_url: String,
    },
    /// Score S-PROG, persistence, and pure advection on fetched storm directories.
    Score {
        #[arg(long)]
        data_dir: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "10,20,30,45,60,90")]
        leads: String,
        #[arg(long, value_enum, default_value_t = SplitFilter::All)]
        split: SplitFilter,
        #[arg(long, default_value_t = 180)]
        tolerance_s: i64,
        /// Optional directory receiving aligned input/truth grids for external pySTEPS scoring.
        #[arg(long)]
        export_inputs: Option<PathBuf>,
    },
}

/// Aggregate score row for one `(split, method, lead_min, threshold_dbz)`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreRow {
    pub split: Split,
    pub method: String,
    pub lead_min: i64,
    pub threshold_dbz: f64,
    pub cases: usize,
    pub cells: u64,
    pub hits: u64,
    pub misses: u64,
    pub false_alarms: u64,
    pub pod: Option<f64>,
    pub far: Option<f64>,
    pub csi: Option<f64>,
    pub bias: Option<f64>,
    pub fss_10km: Option<f64>,
    pub fss_30km: Option<f64>,
}

/// Per-case summary recorded in the JSON report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseOutcome {
    pub id: String,
    pub split: Split,
    pub anchor: String,
    pub input_interval_min: f64,
    pub leads_scored: Vec<i64>,
    pub skipped_reason: Option<String>,
}

/// Complete JSON output written by `radar nowcast-eval score`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreReport {
    pub schema_version: u32,
    pub generated_at: String,
    pub leads_min: Vec<i64>,
    pub thresholds_dbz: Vec<f64>,
    pub fss_radii_km: Vec<f64>,
    pub cases: Vec<CaseOutcome>,
    pub scoreboard: Vec<ScoreRow>,
}

/// Run the `radar nowcast-eval` subcommand.
pub async fn run(args: EvalArgs) -> Result<()> {
    match args.cmd {
        EvalCmd::Fetch {
            catalog,
            out,
            split,
            max_cases,
            step_min,
            base_url,
        } => {
            let fetched =
                fetch_catalog(&catalog, &out, split, max_cases, step_min, &base_url).await?;
            println!("fetched {fetched} storm cases into {}", out.display());
            Ok(())
        }
        EvalCmd::Score {
            data_dir,
            out,
            leads,
            split,
            tolerance_s,
            export_inputs,
        } => {
            let leads_min = parse_leads(&leads)?;
            let report = score_dataset(
                &data_dir,
                &leads_min,
                split,
                tolerance_s,
                export_inputs.as_deref(),
            )?;
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out, serde_json::to_string_pretty(&report)? + "\n")
                .with_context(|| format!("writing {}", out.display()))?;
            print_scoreboard(&report);
            Ok(())
        }
    }
}

fn parse_leads(raw: &str) -> Result<Vec<i64>> {
    let mut leads = Vec::new();
    for part in raw.split(',') {
        let v: i64 = part
            .trim()
            .parse()
            .with_context(|| format!("invalid lead minute {part:?}"))?;
        ensure!(v > 0, "lead minutes must be positive, got {v}");
        leads.push(v);
    }
    leads.sort_unstable();
    leads.dedup();
    ensure!(!leads.is_empty(), "need at least one lead");
    Ok(leads)
}

/// Neighborhood Fractions Skill Score (Roberts & Lean 2008) via a 2D summed-area table.
///
/// Only cells with finite observations above [`UNKNOWN_BELOW`] participate. Returns `None` when no
/// valid cells exist or both forecast and observed fractions are identically zero.
pub fn fss(
    forecast: &Field2<f32>,
    observed: &Field2<f32>,
    threshold: f64,
    radius_cells: usize,
) -> Option<f64> {
    let (w, h) = (observed.width(), observed.height());
    if w == 0 || h == 0 || forecast.width() != w || forecast.height() != h {
        return None;
    }
    let stride = w + 1;
    let mut sat_f = vec![0u64; (h + 1) * stride];
    let mut sat_o = vec![0u64; (h + 1) * stride];
    let mut sat_n = vec![0u64; (h + 1) * stride];
    for y in 0..h {
        let mut rf = 0u64;
        let mut ro = 0u64;
        let mut rn = 0u64;
        for x in 0..w {
            let idx = y * w + x;
            let o = f64::from(observed.as_slice()[idx]);
            if o.is_finite() && o > UNKNOWN_BELOW {
                let f = f64::from(forecast.as_slice()[idx]);
                rn += 1;
                if o >= threshold {
                    ro += 1;
                }
                if f.is_finite() && f >= threshold {
                    rf += 1;
                }
            }
            let out_idx = (y + 1) * stride + (x + 1);
            sat_f[out_idx] = sat_f[y * stride + (x + 1)] + rf;
            sat_o[out_idx] = sat_o[y * stride + (x + 1)] + ro;
            sat_n[out_idx] = sat_n[y * stride + (x + 1)] + rn;
        }
    }
    let rect = |sat: &[u64], x0: usize, y0: usize, x1: usize, y1: usize| -> u64 {
        sat[y1 * stride + x1] + sat[y0 * stride + x0]
            - sat[y0 * stride + x1]
            - sat[y1 * stride + x0]
    };
    let mut num = 0.0f64;
    let mut den = 0.0f64;
    for y in 0..h {
        let y0 = y.saturating_sub(radius_cells);
        let y1 = (y + radius_cells + 1).min(h);
        for x in 0..w {
            let x0 = x.saturating_sub(radius_cells);
            let x1 = (x + radius_cells + 1).min(w);
            let n = rect(&sat_n, x0, y0, x1, y1);
            if n == 0 {
                continue;
            }
            let fn_val = rect(&sat_f, x0, y0, x1, y1) as f64 / n as f64;
            let on_val = rect(&sat_o, x0, y0, x1, y1) as f64 / n as f64;
            let diff = fn_val - on_val;
            num += diff * diff;
            den += fn_val * fn_val + on_val * on_val;
        }
    }
    if den == 0.0 {
        return None;
    }
    Some((1.0 - num / den).clamp(0.0, 1.0))
}

fn cell_size_km(lats: &[f64], lons: &[f64]) -> f64 {
    if lats.len() < 2 || lons.len() < 2 {
        return 1.0;
    }
    let dlat = (lats[0] - lats[lats.len() - 1]).abs() / (lats.len() - 1) as f64;
    let dlon = (lons[lons.len() - 1] - lons[0]).abs() / (lons.len() - 1) as f64;
    let mid_lat = 0.5 * (lats[0] + lats[lats.len() - 1]);
    let dy = dlat * 111.32;
    let dx = dlon * 111.32 * mid_lat.to_radians().cos().max(0.1);
    (0.5 * (dx + dy)).max(0.5)
}

fn radius_cells_for(km: f64, spacing_km: f64) -> usize {
    ((km / spacing_km).round() as usize).max(1)
}

fn pure_advection_forecasts(
    anchor: &Field2<f32>,
    uv: &crate::motion::Velocity,
    lead_steps_list: &[f64],
) -> Vec<Field2<f32>> {
    let (w, h) = (anchor.width(), anchor.height());
    let mut disp = Displacement::zeros(w, h);
    let mut current_t = 0.0f64;
    let mut out = Vec::with_capacity(lead_steps_list.len());
    for &lead in lead_steps_list {
        let dt = lead - current_t;
        if dt > 0.0 {
            advect_segment(&mut disp, uv.x.as_slice(), uv.y.as_slice(), dt);
            current_t = lead;
        }
        let warped = warp(anchor.as_slice(), &disp, f64::NAN)
            .into_iter()
            .map(|v| v as f32)
            .collect();
        out.push(Field2::new(w, h, warped).expect("same shape"));
    }
    out
}

#[derive(Default)]
struct BucketAgg {
    cases: usize,
    cells: u64,
    counts: Counts,
    fss_10_sum: f64,
    fss_10_n: usize,
    fss_30_sum: f64,
    fss_30_n: usize,
}

/// Score every storm subdirectory in `data_dir` across `leads_min`.
pub fn score_dataset(
    data_dir: &Path,
    leads_min: &[i64],
    split_filter: SplitFilter,
    tolerance_s: i64,
    export_inputs: Option<&Path>,
) -> Result<ScoreReport> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(data_dir)
        .with_context(|| format!("reading {}", data_dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir() && p.join(CASE_FILE).is_file())
        .collect();
    dirs.sort();
    ensure!(
        !dirs.is_empty(),
        "no storm cases found in {}",
        data_dir.display()
    );

    let mut aggs: BTreeMap<(Split, &'static str, i64, i64), BucketAgg> = BTreeMap::new();
    let mut outcomes = Vec::new();

    for case_dir in dirs {
        let case: StormCase = serde_json::from_str(&fs::read_to_string(case_dir.join(CASE_FILE))?)?;
        case.validate()?;
        if !split_filter.matches(case.split) {
            continue;
        }
        let frames_dir = case_dir.join(GRID_LAYER);
        let all_candidates = inputs::list_metas(&frames_dir);
        let pre_anchor: Vec<_> = all_candidates
            .iter()
            .filter(|c| c.time.is_some_and(|t| t <= case.anchor))
            .cloned()
            .collect();
        let chosen = select_input_grids(&pre_anchor, INPUT_STEP_MIN, INPUT_FRAMES);
        let mut loaded = Vec::new();
        for c in &chosen {
            if let Some(g) = inputs::load_grid(&c.item) {
                loaded.push((g, c.time, c.stem.clone()));
            }
        }
        if loaded.len() < MIN_INPUT_FRAMES {
            outcomes.push(CaseOutcome {
                id: case.id,
                split: case.split,
                anchor: isoformat_utc(&case.anchor),
                input_interval_min: 0.0,
                leads_scored: vec![],
                skipped_reason: Some(format!("only {} input frames", loaded.len())),
            });
            continue;
        }
        let times: Vec<_> = loaded.iter().filter_map(|(_, t, _)| *t).collect();
        let interval = match input_interval_min(&times, MAX_INPUT_GAP_MIN, INPUT_STEP_MIN) {
            Ok(iv) => iv,
            Err(ivs) => {
                outcomes.push(CaseOutcome {
                    id: case.id,
                    split: case.split,
                    anchor: isoformat_utc(&case.anchor),
                    input_interval_min: 0.0,
                    leads_scored: vec![],
                    skipped_reason: Some(format!("invalid input cadence {ivs:?}")),
                });
                continue;
            }
        };
        let lats = loaded[0].0.lats.clone();
        let lons = loaded[0].0.lons.clone();
        let anchor_time = times.last().copied().unwrap_or(case.anchor);
        let mut frames: Vec<Field2<f32>> = loaded.into_iter().map(|(g, _, _)| g.values).collect();
        for f in &mut frames {
            f.mask_below(-100.0);
        }
        let spacing_km = cell_size_km(&lats, &lons);
        let r10 = radius_cells_for(FSS_RADII_KM[0], spacing_km);
        let r30 = radius_cells_for(FSS_RADII_KM[1], spacing_km);
        let steps: Vec<f64> = leads_min.iter().map(|&m| m as f64 / interval).collect();

        let uv = estimate_motion(&frames, MOTION_STRIDE, &MotionParams::radar_ng())
            .with_context(|| format!("motion for {}", case.id))?;
        let sprog_fc = forecast(&frames, &uv, &steps, &SprogParams::radar_ng())
            .with_context(|| format!("S-PROG for {}", case.id))?;
        let anchor_field = frames.last().expect("non-empty").clone();
        let adv_fc = pure_advection_forecasts(&anchor_field, &uv, &steps);

        let mut leads_scored = Vec::new();
        let mut exported_truth = Vec::new();
        for (idx, &lead_min) in leads_min.iter().enumerate() {
            let target = anchor_time + Duration::minutes(lead_min);
            let obs_cand = all_candidates
                .iter()
                .filter_map(|c| {
                    let t = c.time?;
                    let dt = (t - target).num_seconds().abs();
                    (dt <= tolerance_s).then_some((dt, c))
                })
                .min_by_key(|(dt, _)| *dt)
                .map(|(_, c)| c);
            let Some(obs_cand) = obs_cand else {
                continue;
            };
            let Some(mut obs_grid) = inputs::load_grid(&obs_cand.item) else {
                continue;
            };
            obs_grid.values.mask_below(-100.0);
            leads_scored.push(lead_min);
            exported_truth.push((lead_min, obs_cand.stem.clone(), obs_grid.values.clone()));

            let methods = [
                ("sprog", &sprog_fc.fields[idx]),
                ("advection", &adv_fc[idx]),
                ("persistence", &anchor_field),
            ];
            for (method, pred) in methods {
                for &thr in &THRESHOLDS_DBZ {
                    let (counts, cells) = skill::contingency(pred, &obs_grid.values, thr);
                    let f10 = fss(pred, &obs_grid.values, thr, r10);
                    let f30 = fss(pred, &obs_grid.values, thr, r30);
                    let entry = aggs
                        .entry((case.split, method, lead_min, thr as i64))
                        .or_default();
                    entry.cases += 1;
                    entry.cells += cells;
                    entry.counts.add(&counts);
                    if let Some(v) = f10 {
                        entry.fss_10_sum += v;
                        entry.fss_10_n += 1;
                    }
                    if let Some(v) = f30 {
                        entry.fss_30_sum += v;
                        entry.fss_30_n += 1;
                    }
                }
            }
        }

        if let Some(export_root) = export_inputs {
            export_case(
                export_root,
                &case,
                interval,
                &lats,
                &lons,
                &chosen,
                &exported_truth,
            )?;
        }

        outcomes.push(CaseOutcome {
            id: case.id,
            split: case.split,
            anchor: isoformat_utc(&anchor_time),
            input_interval_min: interval,
            leads_scored,
            skipped_reason: None,
        });
    }

    let scoreboard = aggs
        .into_iter()
        .map(|((split, method, lead_min, thr_i), agg)| {
            let s = skill::scores(&agg.counts);
            let mean = |sum: f64, n: usize| {
                if n == 0 {
                    None
                } else {
                    skill::round3(sum / n as f64)
                }
            };
            ScoreRow {
                split,
                method: method.to_string(),
                lead_min,
                threshold_dbz: thr_i as f64,
                cases: agg.cases,
                cells: agg.cells,
                hits: agg.counts.hits,
                misses: agg.counts.misses,
                false_alarms: agg.counts.false_alarms,
                pod: s.pod,
                far: s.far,
                csi: s.csi,
                bias: s.bias,
                fss_10km: mean(agg.fss_10_sum, agg.fss_10_n),
                fss_30km: mean(agg.fss_30_sum, agg.fss_30_n),
            }
        })
        .collect();

    Ok(ScoreReport {
        schema_version: 1,
        generated_at: isoformat_utc(&Utc::now()),
        leads_min: leads_min.to_vec(),
        thresholds_dbz: THRESHOLDS_DBZ.to_vec(),
        fss_radii_km: FSS_RADII_KM.to_vec(),
        cases: outcomes,
        scoreboard,
    })
}

fn export_case(
    root: &Path,
    case: &StormCase,
    interval_min: f64,
    lats: &[f64],
    lons: &[f64],
    inputs: &[crate::select::Candidate<PathBuf>],
    truth: &[(i64, String, Field2<f32>)],
) -> Result<()> {
    let dir = root.join(&case.id);
    let cfg = GridConfig::with_dir(&dir);
    let mut input_stems = Vec::new();
    for c in inputs {
        if let Some(g) = inputs::load_grid(&c.item) {
            let input = GridInput::new(g.values.as_slice(), &g.lats, &g.lons, "dBZ");
            grid_dump::write_grid(&cfg, "inputs", &c.stem, &input)?;
            input_stems.push(c.stem.clone());
        }
    }
    let mut truth_entries = Vec::new();
    for (lead_min, stem, field) in truth {
        let key = format!("lead_{lead_min:03}m");
        let input = GridInput::new(field.as_slice(), lats, lons, "dBZ");
        grid_dump::write_grid(&cfg, "truth", &key, &input)?;
        truth_entries.push(json!({ "lead_min": lead_min, "valid": stem, "key": key }));
    }
    fs::create_dir_all(&dir)?;
    let manifest = json!({
        "id": case.id,
        "split": case.split,
        "anchor": isoformat_utc(&case.anchor),
        "input_interval_min": interval_min,
        "width": lons.len(),
        "height": lats.len(),
        "lat_min": lats.last().copied(),
        "lat_max": lats.first().copied(),
        "lon_min": lons.first().copied(),
        "lon_max": lons.last().copied(),
        "inputs": input_stems,
        "truth": truth_entries,
    });
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest)? + "\n",
    )?;
    Ok(())
}

fn print_scoreboard(report: &ScoreReport) {
    println!(
        "{:<8} {:<12} {:>4} {:>4} {:>5} {:>6} {:>6} {:>6} {:>7} {:>7}",
        "split", "method", "lead", "dBZ", "n", "CSI", "POD", "FAR", "FSS10", "FSS30"
    );
    let fmt = |v: Option<f64>| v.map_or_else(|| "-".to_string(), |x| format!("{x:.3}"));
    for r in &report.scoreboard {
        println!(
            "{:<8} {:<12} {:>4} {:>4.0} {:>5} {:>6} {:>6} {:>6} {:>7} {:>7}",
            r.split.as_str(),
            r.method,
            r.lead_min,
            r.threshold_dbz,
            r.cases,
            fmt(r.csi),
            fmt(r.pod),
            fmt(r.far),
            fmt(r.fss_10km),
            fmt(r.fss_30km)
        );
    }
}

async fn fetch_catalog(
    catalog_path: &Path,
    out_dir: &Path,
    split_filter: SplitFilter,
    max_cases: Option<usize>,
    step_min: i64,
    base_url: &str,
) -> Result<usize> {
    ensure!(step_min > 0, "--step-min must be positive");
    let text = fs::read_to_string(catalog_path)
        .with_context(|| format!("reading {}", catalog_path.display()))?;
    let catalog: StormCatalog = serde_json::from_str(&text)
        .with_context(|| format!("parsing {}", catalog_path.display()))?;
    let s3 = S3Client::new(radar_grib::http::client()?, base_url.to_string());
    let mut fetched = 0usize;
    for case in catalog.cases {
        case.validate()?;
        if !split_filter.matches(case.split) {
            continue;
        }
        if max_cases.is_some_and(|max| fetched >= max) {
            break;
        }
        let case_dir = out_dir.join(&case.id);
        fs::create_dir_all(&case_dir)?;
        fs::write(
            case_dir.join(CASE_FILE),
            serde_json::to_string_pretty(&case)? + "\n",
        )?;
        let keys = gmrms::list_keys_between(
            &s3,
            MRMS_PREFIX,
            case.start - Duration::minutes(5),
            case.end + Duration::minutes(5),
        )
        .await?;
        let mut listed: Vec<(DateTime<Utc>, String)> = keys
            .into_iter()
            .filter_map(|k| gmrms::key_time(&k).ok().map(|t| (t, k)))
            .collect();
        listed.sort();
        listed.dedup_by(|a, b| a.0 == b.0);
        let selected = subsample(&listed, case.start, case.end, step_min);
        if selected.is_empty() {
            bail!("no MRMS objects found for {}", case.id);
        }
        let grid_cfg = GridConfig::with_dir(&case_dir);
        for (ts, key) in selected {
            let stem = gmrms::format_valid_time(ts);
            let meta_path = case_dir.join(GRID_LAYER).join(format!("{stem}.meta.json"));
            if meta_path.is_file() {
                continue;
            }
            let (_, gz) = gmrms::fetch_gz(&s3, &key).await?;
            let grid = gmrms::decode_gz(&gz)?;
            let (data, lats, lons) = crop_north_up(&grid, case.bbox)?;
            let input = GridInput::new(&data, &lats, &lons, "dBZ");
            grid_dump::write_grid(&grid_cfg, GRID_LAYER, &stem, &input)?;
        }
        fetched += 1;
    }
    Ok(fetched)
}

fn subsample(
    listed: &[(DateTime<Utc>, String)],
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    step_min: i64,
) -> Vec<(DateTime<Utc>, String)> {
    let mut picked = Vec::new();
    let mut target = start;
    let tol = (step_min * 60) / 2;
    while target <= end {
        if let Some((_, best)) = listed
            .iter()
            .filter_map(|pair| {
                let dt = (pair.0 - target).num_seconds().abs();
                (dt <= tol).then_some((dt, pair))
            })
            .min_by_key(|(dt, _)| *dt)
            && !picked
                .last()
                .is_some_and(|prev: &(DateTime<Utc>, String)| prev.0 == best.0)
        {
            picked.push(best.clone());
        }
        target += Duration::minutes(step_min);
    }
    picked
}

fn crop_north_up(grid: &radar_geo::Grid, bbox: [f64; 4]) -> Result<(Vec<f32>, Vec<f64>, Vec<f64>)> {
    let [lat_min, lon_min, lat_max, lon_max] = bbox;
    let GridGeo::Regular { lats, lons } = &grid.geo else {
        bail!("expected regular MRMS lat/lon grid");
    };
    let normalize_lon = |lon: f64| if lon > 180.0 { lon - 360.0 } else { lon };
    let mut row_idx: Vec<(usize, f64)> = lats
        .iter()
        .enumerate()
        .filter(|(_, lat)| **lat >= lat_min && **lat <= lat_max)
        .map(|(i, lat)| (i, *lat))
        .collect();
    // inputs::load_grid expects descending latitudes (row 0 north).
    row_idx.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut col_idx: Vec<(usize, f64)> = lons
        .iter()
        .enumerate()
        .map(|(j, lon)| (j, normalize_lon(*lon)))
        .filter(|(_, lon)| *lon >= lon_min && *lon <= lon_max)
        .collect();
    col_idx.sort_by(|a, b| a.1.total_cmp(&b.1));
    ensure!(
        row_idx.len() >= 2 && col_idx.len() >= 2,
        "bbox {bbox:?} matched too few grid cells"
    );
    let w = grid.width;
    let mut out = Vec::with_capacity(row_idx.len() * col_idx.len());
    for &(r, _) in &row_idx {
        for &(c, _) in &col_idx {
            let v = grid.values[r * w + c];
            out.push(if v.is_finite() && v > -100.0 {
                v
            } else {
                f32::NAN
            });
        }
    }
    let out_lats: Vec<f64> = row_idx.into_iter().map(|(_, l)| l).collect();
    let out_lons: Vec<f64> = col_idx.into_iter().map(|(_, l)| l).collect();
    Ok((out, out_lats, out_lons))
}
