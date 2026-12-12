//! Public replay revisions in the object store (RFC #389): used when `RADAR_TILES_READ_S3=1`.
//!
//! Layout under `RADAR_S3_PREFIX`:
//! - `replays/<case>/<revision>/...`: the public revision's files, tiles included.
//! - `replays/published/<case>/<revision>.json`: the publication marker (a copy of
//!   `revision.json`), written last. Readers list markers, never the tile objects.
//!
//! Imports and private revisions stay on local scratch disk; only `publish` uploads.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use radar_core::object_store::{self, S3Store};
use serde_json::{Value, json};

/// Object-store root for replays (beside `tiles/` and `grids/`).
pub const ROOT: &str = "replays";
const MARKERS: &str = "published";
const REVISION_FILE: &str = "revision.json";
const UPLOAD_CONCURRENCY: usize = 16;
const USAGE_TTL: Duration = Duration::from_secs(60);

/// The store replays use, when S3 is configured with `RADAR_TILES_READ_S3=1`.
#[must_use]
pub fn store() -> Option<&'static S3Store> {
    object_store::global().filter(|s| s.read_tiles_s3())
}

/// Key of one file inside a revision.
#[must_use]
pub fn object_key(case: &str, revision: &str, rel: &str) -> String {
    format!("{ROOT}/{case}/{revision}/{}", rel.trim_start_matches('/'))
}

/// Key of a revision's publication marker.
#[must_use]
pub fn marker_key(case: &str, revision: &str) -> String {
    format!("{ROOT}/{MARKERS}/{case}/{revision}.json")
}

/// Published revisions of a case with their marker times (unvalidated names).
pub fn published(store: &S3Store, case: &str) -> anyhow::Result<Vec<(String, SystemTime)>> {
    let prefix = format!("{ROOT}/{MARKERS}/{case}/");
    Ok(store
        .list_prefix_blocking(&prefix)?
        .into_iter()
        .filter_map(|o| {
            let name = o.key.strip_prefix(&prefix)?.strip_suffix(".json")?;
            (!name.contains('/')).then(|| {
                (
                    name.to_string(),
                    o.last_modified.unwrap_or(SystemTime::UNIX_EPOCH),
                )
            })
        })
        .collect())
}

static USAGE: Mutex<Option<(Instant, u64)>> = Mutex::new(None);

/// Bytes stored under `replays/`, cached for a minute (quota checks run per frame).
pub fn usage_bytes(store: &S3Store) -> anyhow::Result<u64> {
    let mut cached = USAGE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, bytes)) = *cached
        && at.elapsed() < USAGE_TTL
    {
        return Ok(bytes);
    }
    let bytes = store
        .list_prefix_blocking(&format!("{ROOT}/"))?
        .iter()
        .map(|o| o.size)
        .sum();
    *cached = Some((Instant::now(), bytes));
    Ok(bytes)
}

fn forget_usage() {
    *USAGE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The marker of a published revision, if any.
pub async fn marker(store: &S3Store, case: &str, revision: &str) -> anyhow::Result<Option<Value>> {
    match store.get(&marker_key(case, revision)).await? {
        Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        None => Ok(None),
    }
}

fn content_type(rel: &str) -> &'static str {
    if rel.ends_with(".png") {
        "image/png"
    } else if rel.ends_with(".geojson") {
        "application/geo+json"
    } else if rel.ends_with(".json") {
        "application/json"
    } else {
        "application/octet-stream"
    }
}

/// Regular files of a revision directory, relative paths; dotfiles (tiler markers, locks) skipped.
fn files(dir: &Path) -> anyhow::Result<Vec<(String, PathBuf, u64)>> {
    let mut out = Vec::new();
    let walk = walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'));
    for entry in walk {
        let entry = entry?;
        anyhow::ensure!(
            !entry.file_type().is_symlink(),
            "revision contains a symlink: {}",
            entry.path().display()
        );
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(dir)?
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF-8 path {}", entry.path().display()))?
            .to_string();
        out.push((rel, entry.path().to_path_buf(), entry.metadata()?.len()));
    }
    out.sort();
    Ok(out)
}

/// Upload a verified local public revision; `revision.json` and then the marker go last.
pub async fn upload(
    store: &S3Store,
    dir: &Path,
    case: &str,
    revision: &str,
) -> anyhow::Result<Value> {
    let all = files(dir)?;
    let meta = all
        .iter()
        .find(|(rel, _, _)| rel == REVISION_FILE)
        .ok_or_else(|| anyhow::anyhow!("{} has no {REVISION_FILE}", dir.display()))?
        .clone();
    let body: Vec<_> = all
        .into_iter()
        .filter(|(rel, _, _)| rel != REVISION_FILE)
        .collect();
    let mut tasks = tokio::task::JoinSet::new();
    let mut bytes = 0u64;
    for (rel, path, size) in &body {
        if tasks.len() >= UPLOAD_CONCURRENCY {
            tasks.join_next().await.expect("non-empty")??;
        }
        let (store, key, path) = (store.clone(), object_key(case, revision, rel), path.clone());
        let ct = content_type(rel);
        tasks.spawn(async move {
            let data = tokio::fs::read(&path).await?;
            store.put_immutable(&key, &data, ct).await
        });
        bytes += size;
    }
    while let Some(done) = tasks.join_next().await {
        done??;
    }
    // Every file must be listed at its local size before the revision becomes visible.
    let prefix = object_key(case, revision, "");
    let listed: std::collections::HashMap<String, u64> = store
        .list_prefix(&prefix)
        .await?
        .into_iter()
        .map(|o| (o.key, o.size))
        .collect();
    for (rel, _, size) in &body {
        let key = object_key(case, revision, rel);
        anyhow::ensure!(
            listed.get(&key) == Some(size),
            "uploaded object {key} is missing or has the wrong size"
        );
    }
    let meta_bytes = tokio::fs::read(&meta.1).await?;
    // Reject a competing publication. Conditional writes also protect every payload and the marker.
    anyhow::ensure!(
        store.get(&marker_key(case, revision)).await?.is_none(),
        "{case}/{revision} was published by someone else during this upload"
    );
    store
        .put_immutable(
            &object_key(case, revision, REVISION_FILE),
            &meta_bytes,
            "application/json",
        )
        .await?;
    store
        .put_immutable(&marker_key(case, revision), &meta_bytes, "application/json")
        .await?;
    forget_usage();
    Ok(json!({
        "bucket_prefix": prefix, "objects": body.len() + 1,
        "bytes": bytes + meta.2, "marker": marker_key(case, revision),
    }))
}
