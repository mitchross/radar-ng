//! Tile and grid retention: `tile_cleanup_sweep` (spec-ingest-aux section 8).
//!
//! `cleanup.sh` is retired (DECIDE D-2): it ignored manifest state, never removed versioned runs,
//! and used directory mtime.
//!
//! Ordering rule (spec 8.2): for each expired timestamp directory, the manifest entry is removed first
//! (`remove_frame`, which takes `manifest.lock`), then the directory is deleted. The API therefore never
//! advertises a frame whose tiles are gone. If the manifest write fails, the directory is kept and the
//! sweep fails.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, NaiveDate, Utc};
use radar_core::grid_dump::{GridConfig, GridError, cleanup_old_grids};
use radar_core::manifest::delisted::Delisted;
use radar_core::manifest::packed::{
    observation_bucket_start, packed_buckets, remove_packed_buckets, run_of_bucket,
};
use radar_core::manifest::{ManifestError, read_manifest, remove_frame, remove_frames};
use radar_core::time::parse_iso_as_utc;
use radar_types::payloads::cleanup::TileCleanupResult;
use tracing::info;

/// Per-layer retention in minutes (`LAYER_RETENTION_MIN`, verbatim, plus `precip-24h` and the two
/// global-model layers (`temp-anomaly` too), whose run directories `global_model_cleanup` owns, plus the
/// winter layers).
/// `air-quality` and `ozone` are not here: `aqm_cleanup` owns them.
pub const LAYER_RETENTION_MIN: [(&str, i64); 32] = [
    ("radar", 240),
    ("radar-composite", 240),
    ("precip-24h", 240),
    ("hail-size", 240),
    ("rotation-track", 240),
    ("echo-top", 240),
    ("nowcast", 60),
    ("radar-hrrr", 720),
    ("temperature", 720),
    ("feels-like", 720),
    ("dewpoint", 720),
    ("humidity", 720),
    ("wind", 720),
    ("cape", 720),
    ("precip-type", 720),
    ("precip-accum", 720),
    ("cloud", 720),
    ("nice-day", 720),
    ("stargazing", 720),
    ("radar-gfs", 720),
    ("temperature-gfs", 720),
    ("wind-gfs", 720),
    ("cloud-gfs", 720),
    ("uv", 2160),
    ("temp-anomaly", 2160),
    ("snowfall-forecast", 720),
    ("ice-forecast", 720),
    ("snow-depth", 2880),
    ("snowfall-24h", 2880),
    ("snow-chance-1", 720),
    ("snow-chance-4", 720),
    ("snow-chance-8", 720),
];

/// Time after which the sweep starts no new layer or delete batch; it must end inside the activity's
/// 300 s start-to-close, because every retry starts again at the first layer.
pub const SWEEP_BUDGET: Duration = Duration::from_secs(240);

/// Keys deleted per batch; the budget is checked between batches.
const DELETE_BATCH: usize = 500;

/// Age after which an orphaned `.tmp-` staging directory is removed (by its mtime).
pub const STAGING_GRACE_S: f64 = 3600.0;

/// Configuration for the sweep.
#[derive(Debug, Clone)]
pub struct TileCleanupConfig {
    /// `TILE_DIR`.
    pub tile_dir: PathBuf,
    /// `STATE_DIR` (manifest).
    pub state_dir: PathBuf,
    /// Grid retention settings (`GRID_DIR`, `GRID_MAX_AGE_S`, keep-N layers).
    pub grid: GridConfig,
}

impl TileCleanupConfig {
    /// Reads `TILE_DIR`, `STATE_DIR` and the grid settings, with the code defaults.
    pub fn from_env() -> Result<Self, CleanupError> {
        Ok(Self {
            tile_dir: radar_core::env::path_var("TILE_DIR", "/data/tiles"),
            state_dir: radar_core::env::path_var("STATE_DIR", "/data/state"),
            grid: GridConfig::from_env()?,
        })
    }

    /// Config rooted at the given directories, with default grid settings. Used by tests.
    pub fn new(
        tile_dir: impl Into<PathBuf>,
        state_dir: impl Into<PathBuf>,
        grid_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            tile_dir: tile_dir.into(),
            state_dir: state_dir.into(),
            grid: GridConfig::with_dir(grid_dir),
        }
    }
}

/// Errors from the sweep. A corrupt manifest is an error, so nothing is deleted (fail closed).
#[derive(Debug, thiserror::Error)]
pub enum CleanupError {
    /// Manifest read or write failed.
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    /// Grid retention failed.
    #[error(transparent)]
    Grid(#[from] GridError),
    /// Grid settings from the environment are invalid.
    #[error(transparent)]
    Env(#[from] radar_core::env::EnvError),
    /// Filesystem error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The blocking task panicked or was cancelled.
    #[error("cleanup task failed: {0}")]
    Join(String),
}

/// `tile_cleanup_sweep`: sweeps all 14 layers, then the grid store.
pub async fn tile_cleanup_sweep(
    cfg: &TileCleanupConfig,
) -> Result<TileCleanupResult, CleanupError> {
    let cfg = cfg.clone();
    tokio::task::spawn_blocking(move || tile_cleanup_sweep_at(&cfg, SystemTime::now()))
        .await
        .map_err(|e| CleanupError::Join(e.to_string()))?
}

/// [`tile_cleanup_sweep`] with an explicit clock for the tile sweep. Grid retention uses the system clock
/// (radar-core), as the original Python did.
pub fn tile_cleanup_sweep_at(
    cfg: &TileCleanupConfig,
    now: SystemTime,
) -> Result<TileCleanupResult, CleanupError> {
    let deadline = Instant::now() + SWEEP_BUDGET;
    let mut delisted = Delisted::load(&cfg.state_dir, "tile-cleanup", unix_secs(now))?;
    let mut total = 0i64;
    let mut layers_swept = 0i64;
    for (layer, retention_min) in LAYER_RETENTION_MIN {
        if Instant::now() >= deadline {
            tracing::warn!(
                next_layer = layer,
                layers_swept,
                "tile_cleanup_budget_exhausted"
            );
            break;
        }
        layers_swept += 1;
        let removed = sweep_layer(cfg, layer, retention_min, now, deadline, &mut delisted)?;
        if removed > 0 {
            info!(layer, removed, retention_min, "layer_swept");
        }
        total += removed;
    }
    delisted.save()?;
    let grid_files_removed = cleanup_old_grids(&cfg.grid)?;
    Ok(TileCleanupResult {
        layers_swept,
        tile_dirs_removed: total,
        grid_files_removed: grid_files_removed as i64,
    })
}

/// `_sweep_layer(layer, retention_min)`. Returns the number of directories removed.
///
/// Two layouts are handled: legacy `<layer>/<ts>/` and palette `<layer>/<palette>/<ts>/`. Versioned runs
/// live in `<layer>/<palette>/runs/<run>/`. Removal rules:
/// - a versioned run older than the cutoff goes, unless it is the layer's current manifest run (no manifest edit);
/// - a timestamp directory older than the cutoff: manifest `remove` first, then delete once it has
///   been de-listed for the grace period ([`Delisted`]);
/// - a `.tmp-` or `.tmp` staging directory goes when its mtime is over an hour old;
/// - a name that does not parse as a timestamp is left alone.
pub fn sweep_layer(
    cfg: &TileCleanupConfig,
    layer: &str,
    retention_min: i64,
    now: SystemTime,
    deadline: Instant,
    delisted: &mut Delisted,
) -> Result<i64, CleanupError> {
    if let Some(s3) = radar_core::object_store::global().filter(|s| s.read_tiles_s3()) {
        return sweep_layer_s3(s3, cfg, layer, retention_min, now, true, deadline, delisted);
    }
    let base = cfg.tile_dir.join(layer);
    let now_secs = unix_secs(now);
    let cutoff = now_secs - (retention_min as f64) * 60.0;
    let manifest = read_manifest(&cfg.state_dir)?;
    let mut removed = 0i64;
    if base.exists() {
        let current_run: Option<String> = manifest
            .layers
            .get(layer)
            .and_then(|l| l.extra.get("run_id"))
            .and_then(|v| v.as_str())
            .map(str::to_string);

        let mut candidates: Vec<PathBuf> = Vec::new();
        let mut versioned: Vec<PathBuf> = Vec::new();
        for entry in sorted_children(&base)? {
            if !entry.is_dir() {
                continue;
            }
            let name = file_name(&entry);
            // Staging leftovers (8.5) are candidates wherever they sit. The original Python pseudocode would descend into a
            // top-level `.tmp-` entry as if it were a palette directory and never remove it (deviation D-13).
            if is_staging(&name) || name.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                candidates.push(entry);
                continue;
            }
            let runs_root = entry.join("runs");
            if runs_root.is_dir() {
                versioned.extend(child_dirs(&runs_root)?);
                candidates.extend(
                    child_dirs(&entry)?
                        .into_iter()
                        .filter(|p| file_name(p) != "runs"),
                );
            } else {
                candidates.extend(child_dirs(&entry)?);
            }
        }

        for run_dir in versioned {
            let name = file_name(&run_dir);
            if current_run.as_deref() == Some(name.as_str()) {
                continue;
            }
            let Some(issued) = parse_stamp(&name) else {
                continue;
            };
            if unix_secs_of(&issued) < cutoff {
                let _ = fs::remove_dir_all(&run_dir);
                removed += 1;
            }
        }

        for ts_dir in candidates {
            let name = file_name(&ts_dir);
            if is_staging(&name) {
                if let Ok(modified) = ts_dir.metadata().and_then(|m| m.modified())
                    && unix_secs(modified) < now_secs - STAGING_GRACE_S
                {
                    let _ = fs::remove_dir_all(&ts_dir);
                    removed += 1;
                }
                continue;
            }
            let Some(valid) = parse_stamp(&name) else {
                continue;
            };
            if unix_secs_of(&valid) < cutoff {
                remove_frame(&cfg.state_dir, layer, &name)?;
                if delisted.grace_over(&format!("{layer}/{name}")) {
                    let _ = fs::remove_dir_all(&ts_dir);
                    removed += 1;
                }
            }
        }
    }
    prune_manifest_orphans(&cfg.state_dir, &manifest, layer, cutoff)?;
    if base.exists()
        && let Some(s3) = radar_core::object_store::global()
        && let Err(err) = sweep_layer_s3(
            s3,
            cfg,
            layer,
            retention_min,
            now,
            false,
            deadline,
            delisted,
        )
    {
        tracing::warn!(layer, err = %err, "s3_shadow_tile_cleanup_failed");
    }
    Ok(removed)
}

/// Timestamps in `manifest.layers.<layer>` strictly older than `cutoff` for non-run-based layers.
fn expired_manifest_frames(
    manifest: &radar_core::manifest::Manifest,
    layer: &str,
    cutoff: f64,
) -> Vec<String> {
    let Some(entry) = manifest.layers.get(layer) else {
        return Vec::new();
    };
    if entry.extra.contains_key("run_id") {
        return Vec::new();
    }
    entry
        .frames
        .iter()
        .map(|f| f.timestamp.as_str())
        .chain(entry.timestamps.iter().map(String::as_str))
        .filter(|ts| parse_stamp(ts).is_some_and(|dt| unix_secs_of(&dt) < cutoff))
        .map(str::to_string)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Packed bucket ids in `manifest.layers.<layer>` strictly older than `cutoff` for non-run-based layers.
fn expired_manifest_packed_buckets(
    manifest: &radar_core::manifest::Manifest,
    layer: &str,
    cutoff: f64,
) -> Vec<String> {
    let Some(entry) = manifest.layers.get(layer) else {
        return Vec::new();
    };
    if entry.extra.contains_key("run_id") {
        return Vec::new();
    }
    packed_buckets(manifest, layer)
        .into_iter()
        .filter(|b| packed_bucket_time(&b.id).is_some_and(|t| unix_secs_of(&t) < cutoff))
        .map(|b| b.id)
        .collect()
}

/// Remove expired orphan frame entries and expired packed bucket entries from the manifest.
/// Returns `true` if the manifest was modified.
fn prune_manifest_orphans(
    state_dir: &Path,
    manifest: &radar_core::manifest::Manifest,
    layer: &str,
    cutoff: f64,
) -> Result<bool, CleanupError> {
    let mut changed = false;
    let expired_buckets = expired_manifest_packed_buckets(manifest, layer, cutoff);
    if !expired_buckets.is_empty() {
        let gone: std::collections::BTreeSet<&str> =
            expired_buckets.iter().map(String::as_str).collect();
        remove_packed_buckets(state_dir, layer, |id| gone.contains(id))?;
        changed = true;
    }
    let orphan_frames = expired_manifest_frames(manifest, layer, cutoff);
    if !orphan_frames.is_empty() {
        let refs: Vec<&str> = orphan_frames.iter().map(String::as_str).collect();
        remove_frames(state_dir, layer, &refs)?;
        changed = true;
    }
    Ok(changed)
}

#[allow(clippy::too_many_arguments)]
fn sweep_layer_s3(
    s3: &radar_core::object_store::S3Store,
    cfg: &TileCleanupConfig,
    layer: &str,
    retention_min: i64,
    now: SystemTime,
    update_manifest: bool,
    deadline: Instant,
    delisted: &mut Delisted,
) -> Result<i64, CleanupError> {
    let now_secs = unix_secs(now);
    let cutoff = now_secs - (retention_min as f64) * 60.0;
    let mut manifest = read_manifest(&cfg.state_dir)?;
    let current_run: Option<String> = manifest
        .layers
        .get(layer)
        .and_then(|l| l.extra.get("run_id"))
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let prefix = format!("tiles/{layer}/");
    let objs = s3
        .list_prefix_blocking(&prefix)
        .map_err(|e| CleanupError::Io(std::io::Error::other(e)))?;
    let mut expired = Vec::new();
    let mut expired_frames = std::collections::BTreeSet::new();
    for obj in objs {
        let Some(rel) = obj
            .key
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(".rtb"))
        else {
            continue;
        };
        let parts: Vec<&str> = rel.split('/').collect();
        // `<palette>/runs/<run>/<valid>`
        if parts.len() >= 3 && parts[1] == "runs" {
            let run_name = parts[2];
            if current_run.as_deref() == Some(run_name) {
                continue;
            }
            if let Some(issued) = parse_stamp(run_name)
                && unix_secs_of(&issued) < cutoff
            {
                expired.push(obj.key);
            }
            continue;
        }
        // `<palette>/<ts>` or legacy `<ts>`
        let ts = *parts.last().unwrap_or(&"");
        if let Some(valid) = parse_stamp(ts)
            && unix_secs_of(&valid) < cutoff
        {
            expired_frames.insert(ts.to_string());
            if delisted.grace_over(&format!("{layer}/{ts}")) {
                expired.push(obj.key);
            }
        }
    }
    // Manifest first, in one locked write: de-list the frames and expired packed buckets before
    // their tiles disappear, including orphaned manifest entries with no remaining S3 objects.
    if update_manifest {
        let mut manifest_changed = false;
        let expired_buckets = expired_manifest_packed_buckets(&manifest, layer, cutoff);
        if !expired_buckets.is_empty() {
            let gone: std::collections::BTreeSet<&str> =
                expired_buckets.iter().map(String::as_str).collect();
            remove_packed_buckets(&cfg.state_dir, layer, |id| gone.contains(id))?;
            manifest_changed = true;
        }
        expired_frames.extend(expired_manifest_frames(&manifest, layer, cutoff));
        if !expired_frames.is_empty() {
            let frames: Vec<&str> = expired_frames.iter().map(String::as_str).collect();
            remove_frames(&cfg.state_dir, layer, &frames)?;
            manifest_changed = true;
        }
        if manifest_changed {
            manifest = read_manifest(&cfg.state_dir)?;
        }
    }
    let mut removed = delete_keys(s3, &expired, deadline)?;
    removed += sweep_packed_s3(
        s3,
        &manifest,
        layer,
        current_run.as_deref(),
        cutoff,
        deadline,
        delisted,
    )?;
    Ok(removed)
}

fn packed_object_stem(rel: &str) -> Option<&str> {
    if rel.contains('/') {
        return None;
    }
    if let Some(stem) = rel
        .strip_suffix(".rtb")
        .or_else(|| rel.strip_suffix(".bucket.json"))
    {
        return Some(stem);
    }
    let before_rts = rel.strip_suffix(".rts")?;
    let (stem, slot) = before_rts.rsplit_once(".s")?;
    (!stem.is_empty() && !slot.is_empty() && slot.bytes().all(|b| b.is_ascii_digit()))
        .then_some(stem)
}

/// Delete `tiles/packed/<layer>/<bucket>.{rtb,bucket.json}` and `.s<NN>.rts` objects older than
/// `cutoff` once their grace period has run out. The ingest cleanups only remove local bucket
/// directories, so without this the S3 copies are never deleted. A bucket the manifest still
/// lists, or one of the layer's current run, is kept.
fn sweep_packed_s3(
    s3: &radar_core::object_store::S3Store,
    manifest: &radar_core::manifest::Manifest,
    layer: &str,
    current_run: Option<&str>,
    cutoff: f64,
    deadline: Instant,
    delisted: &mut Delisted,
) -> Result<i64, CleanupError> {
    let listed: std::collections::BTreeSet<String> = packed_buckets(manifest, layer)
        .into_iter()
        .map(|b| b.id)
        .collect();
    let prefix = format!("tiles/packed/{layer}/");
    let objs = s3
        .list_prefix_blocking(&prefix)
        .map_err(|e| CleanupError::Io(std::io::Error::other(e)))?;
    let mut expired = Vec::new();
    for obj in objs {
        let Some(id) = obj.key.strip_prefix(&prefix).and_then(packed_object_stem) else {
            continue;
        };
        if listed.contains(id) || current_run == Some(run_of_bucket(id)) {
            continue;
        }
        if packed_bucket_time(id).is_some_and(|t| unix_secs_of(&t) < cutoff)
            && delisted.grace_over(&format!("packed/{layer}/{id}"))
        {
            expired.push(obj.key);
        }
    }
    delete_keys(s3, &expired, deadline)
}

/// Delete `keys` in batches of [`DELETE_BATCH`] until `deadline`; keys left over go in the next sweep.
fn delete_keys(
    s3: &radar_core::object_store::S3Store,
    keys: &[String],
    deadline: Instant,
) -> Result<i64, CleanupError> {
    let mut removed = 0i64;
    for batch in keys.chunks(DELETE_BATCH) {
        if Instant::now() >= deadline {
            break;
        }
        removed += s3
            .delete_many_blocking(batch)
            .map_err(|e| CleanupError::Io(std::io::Error::other(e)))? as i64;
    }
    Ok(removed)
}

/// Newest time a packed bucket covers: an observation window's end, a nowcast anchor, or a run's init.
fn packed_bucket_time(id: &str) -> Option<DateTime<Utc>> {
    if let Some(start) = observation_bucket_start(id) {
        return Some(
            start
                + chrono::Duration::minutes(
                    radar_core::manifest::packed::OBSERVATION_BUCKET_MINUTES,
                ),
        );
    }
    parse_stamp(run_of_bucket(id))
}

/// Parses a frame or run directory name as a timestamp. ISO 8601 with an offset is exact. A naive value, a
/// `YYYYMMDD_HH` run id or a bare date is taken as UTC (the container is UTC; a naive `.timestamp()` would use local time).
pub fn parse_stamp(name: &str) -> Option<DateTime<Utc>> {
    if let Some(dt) = parse_iso_as_utc(name) {
        return Some(dt);
    }
    if let Some(init) = radar_grib::hrrr::parse_run_id(name) {
        return Some(init);
    }
    NaiveDate::parse_from_str(name, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|n| n.and_utc())
}

/// Atomic-render staging names (spec 8.5): contains `.tmp-` or ends in `.tmp`.
fn is_staging(name: &str) -> bool {
    name.contains(".tmp-") || name.ends_with(".tmp")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string()
}

fn sorted_children(dir: &Path) -> Result<Vec<PathBuf>, std::io::Error> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    out.sort();
    Ok(out)
}

fn child_dirs(dir: &Path) -> Result<Vec<PathBuf>, std::io::Error> {
    Ok(fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|p| p.is_dir())
        .collect())
}

fn unix_secs(t: SystemTime) -> f64 {
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn unix_secs_of(dt: &DateTime<Utc>) -> f64 {
    dt.timestamp_micros() as f64 / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_table_has_eighteen_layers_and_no_aqm() {
        assert_eq!(LAYER_RETENTION_MIN.len(), 32);
        assert!(
            LAYER_RETENTION_MIN
                .iter()
                .all(|(l, _)| *l != "air-quality" && *l != "ozone")
        );
    }

    #[test]
    fn stamps_parse_with_offset_naive_and_date_only() {
        assert!(parse_stamp("2026-07-16T12:00:00+00:00").is_some());
        assert!(parse_stamp("2026-07-16T12:00:00").is_some());
        assert!(parse_stamp("2026-07-16").is_some());
        assert!(parse_stamp(".2026-07-16T12:00:00+00:00.tmp-abc").is_none());
        assert!(parse_stamp("not-a-time").is_none());
        assert_eq!(
            parse_stamp("20261128_20"),
            parse_stamp("2026-11-28T20:00:00+00:00")
        );
    }

    #[test]
    fn packed_bucket_times_cover_observation_nowcast_and_run_ids() {
        let at = |s: &str| parse_stamp(s).unwrap();
        assert_eq!(
            packed_bucket_time("2026-11-28T20:30:00Z"),
            Some(at("2026-11-28T21:00:00+00:00"))
        );
        assert_eq!(
            packed_bucket_time("2026-11-28T20:47:50+00:00"),
            Some(at("2026-11-28T20:47:50+00:00"))
        );
        assert_eq!(
            packed_bucket_time("20261128_20.p2"),
            Some(at("2026-11-28T20:00:00+00:00"))
        );
        assert_eq!(packed_bucket_time("not-a-bucket"), None);
    }

    /// Path-style mock S3 holding `keys`: ListObjectsV2 and DELETE only.
    fn mock_s3(keys: &[&str]) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Write};
        let objects = std::sync::Arc::new(std::sync::Mutex::new(
            keys.iter().map(|k| (*k).to_string()).collect::<Vec<_>>(),
        ));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let store = std::sync::Arc::clone(&objects);
        std::thread::spawn(move || {
            for mut sock in listener.incoming().flatten() {
                let mut reader = BufReader::new(sock.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim_end().is_empty() {
                        break;
                    }
                }
                let target = first.split_whitespace().nth(1).unwrap_or_default();
                let body = if first.starts_with("DELETE") {
                    let key = target.trim_start_matches("/radar/").replace("%3A", ":");
                    store.lock().unwrap().retain(|k| *k != key);
                    String::new()
                } else {
                    let mut xml =
                        String::from("<ListBucketResult><IsTruncated>false</IsTruncated>");
                    for k in store.lock().unwrap().iter() {
                        xml.push_str(&format!(
                            "<Contents><Key>{k}</Key><Size>1</Size></Contents>"
                        ));
                    }
                    xml + "</ListBucketResult>"
                };
                let status = if first.starts_with("DELETE") {
                    "204 No Content"
                } else {
                    "200 OK"
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(head.as_bytes());
                let _ = sock.write_all(body.as_bytes());
            }
        });
        (format!("http://{addr}"), objects)
    }

    fn mock_store(endpoint: String, dir: &Path) -> radar_core::object_store::S3Store {
        radar_core::object_store::S3Store::new(radar_core::object_store::S3Config {
            endpoint,
            bucket: "radar".into(),
            access_key_id: "ak".into(),
            secret_access_key: "sk".into(),
            region: "us-east-1".into(),
            prefix: String::new(),
            read_grids_s3: true,
            read_tiles_s3: true,
            grid_dir: dir.join("grids"),
            tile_dir: dir.join("tiles"),
        })
        .unwrap()
    }

    #[test]
    fn delete_keys_stops_at_the_deadline() {
        let keys: Vec<String> = (0..DELETE_BATCH + 3)
            .map(|i| format!("tiles/radar/{i}.rtb"))
            .collect();
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        let (endpoint, objects) = mock_s3(&refs);
        let dir = tempfile::tempdir().unwrap();
        let s3 = mock_store(endpoint, dir.path());

        assert_eq!(delete_keys(&s3, &keys, Instant::now()).unwrap(), 0);
        assert_eq!(objects.lock().unwrap().len(), keys.len());

        let removed = delete_keys(&s3, &keys, Instant::now() + SWEEP_BUDGET).unwrap();
        assert_eq!(removed, keys.len() as i64);
        assert!(objects.lock().unwrap().is_empty());
    }

    #[test]
    fn packed_s3_sweep_deletes_only_expired_unprotected_buckets() {
        let keys = [
            "tiles/packed/radar/2026-11-28T20:30:00Z.rtb",
            "tiles/packed/radar/2026-11-28T20:30:00Z.bucket.json",
            "tiles/packed/radar/2026-11-28T20:30:00Z.s00.rts",
            "tiles/packed/radar/2026-12-10T05:30:00Z.rtb",
            "tiles/packed/radar/20261128_20.p1.rtb",
            "tiles/packed/radar/20261128_20.p1.s02.rts",
            "tiles/packed/radar/20261128_21.rtb",
            "tiles/packed/radar/20261128_21.s00.rts",
            "tiles/packed/radar/sub/2026-11-28T20:30:00Z.rtb",
        ];
        let (endpoint, objects) = mock_s3(&keys);
        let dir = tempfile::tempdir().unwrap();
        let s3 = mock_store(endpoint, dir.path());
        let manifest = read_manifest(dir.path()).unwrap();
        let cutoff = unix_secs_of(&parse_stamp("2026-12-10T04:00:00+00:00").unwrap());

        let sweep = |now: f64| {
            let mut delisted = Delisted::load(dir.path(), "test", now).unwrap();
            let removed = sweep_packed_s3(
                &s3,
                &manifest,
                "radar",
                Some("20261128_21"),
                cutoff,
                Instant::now() + SWEEP_BUDGET,
                &mut delisted,
            )
            .unwrap();
            delisted.save().unwrap();
            removed
        };
        assert_eq!(sweep(0.0), 0, "first sighting starts the grace clock");
        assert_eq!(objects.lock().unwrap().len(), keys.len());
        let grace = radar_core::manifest::delisted::DELETE_GRACE_SECS;
        assert_eq!(sweep(grace), 5);
        assert_eq!(
            *objects.lock().unwrap(),
            [
                "tiles/packed/radar/2026-12-10T05:30:00Z.rtb",
                "tiles/packed/radar/20261128_21.rtb",
                "tiles/packed/radar/20261128_21.s00.rts",
                "tiles/packed/radar/sub/2026-11-28T20:30:00Z.rtb",
            ]
        );
    }

    #[test]
    fn sweep_layer_s3_prunes_orphan_manifest_frames_and_leaves_run_layers_alone() {
        use radar_core::manifest::{AddOptions, ReplaceOptions, add_frame, replace_layer};

        let (endpoint, _objects) = mock_s3(&[]);
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        fs::create_dir_all(&state).unwrap();
        let s3 = mock_store(endpoint, dir.path());
        let cfg = TileCleanupConfig::new(dir.path().join("tiles"), &state, dir.path().join("grid"));

        let add_opts = AddOptions {
            palettes: vec!["classic".into()],
            ..Default::default()
        };
        add_frame(&state, "radar", "2026-11-10T17:15:49+00:00", &add_opts).unwrap();
        add_frame(&state, "radar", "2026-12-24T16:30:00+00:00", &add_opts).unwrap();

        let mut meta = serde_json::Map::new();
        meta.insert("run_id".into(), serde_json::json!("20261224_12"));
        replace_layer(
            &state,
            "radar-hrrr",
            &["2026-11-10T17:00:00+00:00".to_string()],
            &ReplaceOptions {
                palettes: vec!["classic".into()],
                layer_metadata: Some(meta),
                ..Default::default()
            },
        )
        .unwrap();

        let now = SystemTime::from(parse_stamp("2026-12-24T17:00:00+00:00").unwrap());
        let mut delisted = Delisted::load(&state, "test", unix_secs(now)).unwrap();
        sweep_layer_s3(
            &s3,
            &cfg,
            "radar",
            240,
            now,
            true,
            Instant::now() + SWEEP_BUDGET,
            &mut delisted,
        )
        .unwrap();
        sweep_layer_s3(
            &s3,
            &cfg,
            "radar-hrrr",
            720,
            now,
            true,
            Instant::now() + SWEEP_BUDGET,
            &mut delisted,
        )
        .unwrap();

        let manifest = read_manifest(&state).unwrap();
        assert_eq!(
            manifest.layers["radar"].timestamps,
            vec!["2026-12-24T16:30:00+00:00"]
        );
        assert_eq!(
            manifest.layers["radar-hrrr"].timestamps,
            vec!["2026-11-10T17:00:00+00:00"]
        );
    }

    #[test]
    fn sweep_layer_s3_delists_expired_packed_buckets_and_deletes_after_grace() {
        use radar_core::manifest::packed::{PackedBucket, PackedLayout, upsert_packed_bucket};
        use radar_core::manifest::{AddOptions, add_frame};

        let keys = [
            "tiles/packed/radar/2026-12-24T04:00:00Z.rtb",
            "tiles/packed/radar/2026-12-24T04:00:00Z.bucket.json",
            "tiles/packed/radar/2026-12-24T16:30:00Z.rtb",
        ];
        let (endpoint, objects) = mock_s3(&keys);
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        fs::create_dir_all(&state).unwrap();
        let s3 = mock_store(endpoint, dir.path());
        let cfg = TileCleanupConfig::new(dir.path().join("tiles"), &state, dir.path().join("grid"));

        let add_opts = AddOptions {
            palettes: vec!["classic".into()],
            ..Default::default()
        };
        add_frame(&state, "radar", "2026-12-24T16:30:00+00:00", &add_opts).unwrap();
        let layout = PackedLayout {
            tile_size: 512,
            min_zoom: 3,
            max_zoom: 6,
            cols: 2,
            max_slots: 24,
            color_key: "reflectivity".into(),
            categorical: false,
            scale: 2.5,
            offset: 0.0,
            types: None,
        };
        upsert_packed_bucket(
            &state,
            "radar",
            &layout,
            &PackedBucket {
                id: "2026-12-24T04:00:00Z".into(),
                v: 1,
                slots: vec!["2026-12-24T04:00:10+00:00".into()],
            },
        )
        .unwrap();
        upsert_packed_bucket(
            &state,
            "radar",
            &layout,
            &PackedBucket {
                id: "2026-12-24T16:30:00Z".into(),
                v: 1,
                slots: vec!["2026-12-24T16:30:10+00:00".into()],
            },
        )
        .unwrap();

        let now = SystemTime::from(parse_stamp("2026-12-24T17:00:00+00:00").unwrap());
        let grace = radar_core::manifest::delisted::DELETE_GRACE_SECS;
        let run = |t: f64| {
            let mut delisted = Delisted::load(&state, "test", t).unwrap();
            let removed = sweep_layer_s3(
                &s3,
                &cfg,
                "radar",
                240,
                now,
                true,
                Instant::now() + SWEEP_BUDGET,
                &mut delisted,
            )
            .unwrap();
            delisted.save().unwrap();
            removed
        };

        assert_eq!(run(0.0), 0, "first sweep de-lists and starts grace clock");
        let manifest = read_manifest(&state).unwrap();
        let ids: Vec<String> = packed_buckets(&manifest, "radar")
            .into_iter()
            .map(|b| b.id)
            .collect();
        assert_eq!(ids, vec!["2026-12-24T16:30:00Z"]);
        assert_eq!(objects.lock().unwrap().len(), 3);

        assert_eq!(run(grace), 2, "expired bucket objects removed after grace");
        assert_eq!(
            *objects.lock().unwrap(),
            ["tiles/packed/radar/2026-12-24T16:30:00Z.rtb"]
        );
    }
}
