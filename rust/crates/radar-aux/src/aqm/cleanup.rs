//! `aqm_cleanup`: removes superseded AQM run directories and stale download cache entries.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use radar_core::manifest::packed::run_of_bucket;
use radar_core::manifest::read_manifest;
use radar_types::payloads::airquality::AqmCleanupResult;

use super::{AQM_LAYER_SPECS, AqmConfig, AqmError, parse_run_id};

/// For each layer and palette, removes run directories whose issue time is before
/// `now - retention_hours`, except the layer's current manifest run. Only whole run directories go.
/// Directories whose names are not run ids are left alone.
pub(crate) fn cleanup_blocking(
    cfg: &AqmConfig,
    retention_hours: i64,
    now: SystemTime,
) -> Result<AqmCleanupResult, AqmError> {
    // Corrupt manifest: error (fail closed), as the original Python did.
    let manifest = read_manifest(&cfg.state_dir)?;
    let now_secs = unix_secs(now);
    let cutoff = now_secs - (retention_hours as f64) * 3600.0;
    let mut removed = 0i64;
    for spec in AQM_LAYER_SPECS.iter() {
        let current = manifest
            .layers
            .get(spec.name)
            .and_then(|layer| layer.extra.get("run_id"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        if let Some(s3) = radar_core::object_store::global().filter(|s| s.read_tiles_s3()) {
            removed += cleanup_aqm_layer_s3(s3, spec.name, current.as_deref(), cutoff);
            continue;
        }
        removed +=
            super::packed::cleanup_buckets(&cfg.tile_dir, spec.name, current.as_deref(), cutoff)?;
        let layer_dir = cfg.tile_dir.join(spec.name);
        if layer_dir.is_dir() {
            for palette_dir in sorted_children(&layer_dir)? {
                let runs_root = palette_dir.join("runs");
                if !runs_root.is_dir() {
                    continue;
                }
                for run_dir in fs::read_dir(&runs_root)? {
                    let run_dir = run_dir?.path();
                    if !run_dir.is_dir() {
                        continue;
                    }
                    let name = run_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_string();
                    if current.as_deref() == Some(name.as_str()) {
                        continue;
                    }
                    let Some(run_dt) = parse_run_id(&name) else {
                        continue;
                    };
                    if unix_secs_of(&run_dt) < cutoff {
                        let _ = fs::remove_dir_all(&run_dir);
                        removed += 1;
                    }
                }
            }
        }
        if let Some(s3) = radar_core::object_store::global() {
            let _ = cleanup_aqm_layer_s3(s3, spec.name, current.as_deref(), cutoff);
        }
    }
    sweep_download_cache(&cfg.tmp_root);
    Ok(AqmCleanupResult {
        tile_dirs_removed: removed,
    })
}

fn cleanup_aqm_layer_s3(
    s3: &radar_core::object_store::S3Store,
    layer: &str,
    current_run: Option<&str>,
    cutoff: f64,
) -> i64 {
    let mut removed = 0i64;
    let prefix = format!("tiles/{layer}/");
    if let Ok(objs) = s3.list_prefix_blocking(&prefix) {
        for obj in objs {
            let Some(rel) = obj.key.strip_prefix(&prefix) else {
                continue;
            };
            let parts: Vec<&str> = rel.split('/').collect();
            if parts.len() >= 3 && parts[1] == "runs" {
                let run_name = parts[2];
                if current_run == Some(run_name) {
                    continue;
                }
                if let Some(run_dt) = parse_run_id(run_name)
                    && unix_secs_of(&run_dt) < cutoff
                {
                    let _ = s3.delete_blocking(&obj.key);
                    removed += 1;
                }
            }
        }
    }
    let packed_prefix = format!("tiles/packed/{layer}/");
    if let Ok(objs) = s3.list_prefix_blocking(&packed_prefix) {
        for obj in objs {
            let Some(rel) = obj.key.strip_prefix(&packed_prefix) else {
                continue;
            };
            let stem = packed_object_stem(rel);
            if packed_bucket_expired(stem, current_run, cutoff) {
                let _ = s3.delete_blocking(&obj.key);
                removed += 1;
            }
        }
    }
    removed
}

fn packed_object_stem(rel: &str) -> &str {
    if rel.contains('/') {
        return "";
    }
    if let Some(stem) = rel
        .strip_suffix(".rtb")
        .or_else(|| rel.strip_suffix(".bucket.json"))
    {
        return stem;
    }
    if let Some(before_rts) = rel.strip_suffix(".rts")
        && let Some((stem, slot)) = before_rts.rsplit_once(".s")
        && !slot.is_empty()
        && slot.bytes().all(|b| b.is_ascii_digit())
    {
        return stem;
    }
    ""
}

/// Whether packed bucket `id` (a run id, or a run's part `<run>.p<k>`) is past `cutoff` and not the current run.
fn packed_bucket_expired(id: &str, current_run: Option<&str>, cutoff: f64) -> bool {
    let run = run_of_bucket(id);
    !id.is_empty()
        && current_run != Some(run)
        && parse_run_id(run).is_some_and(|t| unix_secs_of(&t) < cutoff)
}

/// Keeps only the newest run's download cache. The workflow always runs cleanup last, and the newest run is
/// the only one that can still be rendered. Best effort: errors are ignored.
fn sweep_download_cache(tmp_root: &Path) {
    let cache = tmp_root.join("cache");
    let Ok(entries) = fs::read_dir(&cache) else {
        return;
    };
    let mut runs: Vec<(DateTime<Utc>, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(dt) = parse_run_id(name) {
            runs.push((dt, path));
        }
    }
    runs.sort_by_key(|(dt, _)| *dt);
    if let Some((_, _newest)) = runs.pop() {
        for (_, path) in runs {
            let _ = fs::remove_dir_all(path);
        }
    }
}

fn sorted_children(dir: &Path) -> Result<Vec<PathBuf>, AqmError> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    out.sort();
    Ok(out)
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
    fn packed_parts_expire_with_their_run() {
        let cutoff = unix_secs_of(&parse_run_id("20261211_00").unwrap());
        for id in ["20261129_06", "20261129_06.p1", "20261129_06.p12"] {
            assert!(
                packed_bucket_expired(id, Some("20261211_12"), cutoff),
                "{id}"
            );
        }
        assert_eq!(
            packed_object_stem("20261129_06.p1.s04.rts"),
            "20261129_06.p1"
        );
        assert_eq!(
            packed_object_stem("20261129_06.p1.bucket.json"),
            "20261129_06.p1"
        );
        assert_eq!(packed_object_stem("20261129_06.p1.rtb"), "20261129_06.p1");
        assert!(!packed_bucket_expired(
            "20261129_06.p2",
            Some("20261129_06"),
            cutoff
        ));
        assert!(!packed_bucket_expired("20261211_12.p1", None, cutoff));
        assert!(!packed_bucket_expired("not-a-run.p1", None, cutoff));
        assert!(!packed_bucket_expired("", None, cutoff));
    }
}
