//! Persistent disk cache with stale-on-error and per-key request coalescing for USGS imagery
//! (`/basemap/imagery/{z}/{x}/{y}.jpg`, issue #375).
//!
//! Replaces the external nginx imagery cache with the same policy:
//! - Configurable disk directory (`IMAGERY_CACHE_DIR`) and byte budget (`IMAGERY_DISK_MAX_BYTES`,
//!   default 18 GiB for a 20 Gi PVC), with LRU eviction by last access time.
//! - Freshness TTL (`IMAGERY_FRESH_S`, default 30 days) and inactivity expiry (`IMAGERY_INACTIVE_S`,
//!   default 365 days).
//! - Negative caching of upstream 404s (`IMAGERY_NOT_FOUND_TTL_S`, default 1 day).
//! - Stale-on-error: when a cached 200 tile is past freshness and USGS fails (transport error or
//!   5xx), the stale tile is served instead of returning an error.
//! - Per-key async locking: concurrent misses or refreshes for the same `(z, x, y)` make one
//!   upstream request.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;

/// Tile coordinate key `(z, x, y)`.
pub type ImageryKey = (u8, u64, u64);

const MAGIC: &[u8; 4] = b"RIMG";
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Default freshness window for cached 200 imagery tiles (30 days).
pub const DEFAULT_FRESH_S: u64 = 30 * 86_400;
/// Default negative-cache TTL for 404 responses (1 day).
pub const DEFAULT_NOT_FOUND_TTL_S: u64 = 86_400;
/// Default inactivity expiry (365 days).
pub const DEFAULT_INACTIVE_S: u64 = 365 * 86_400;
/// Default persistent disk byte budget (18 GiB, fitting inside a 20 Gi PVC).
pub const DEFAULT_DISK_MAX_BYTES: u64 = 18 * 1024 * 1024 * 1024;

/// Policy knobs for [`ImageryStore`].
#[derive(Debug, Clone)]
pub struct ImageryPolicy {
    /// Persistent cache directory (`None` = RAM-only mode).
    pub dir: Option<PathBuf>,
    /// Maximum on-disk bytes before LRU eviction.
    pub disk_max_bytes: u64,
    /// Seconds a cached 200 tile is served without revalidation.
    pub fresh_s: u64,
    /// Seconds a cached 404 is served without rechecking USGS.
    pub not_found_ttl_s: u64,
    /// Seconds of inactivity before an entry is eligible for expiry.
    pub inactive_s: u64,
}

/// One cached imagery record (200 tile bytes + headers, or a negative-cached 404).
#[derive(Debug, Clone)]
pub struct CachedEntry {
    /// HTTP status (`200` or `404`).
    pub status: u16,
    /// Tile bytes (empty for 404).
    pub body: Bytes,
    /// Forwarded upstream headers (`ETag`, `Last-Modified`, `Content-Type`).
    pub headers: HeaderMap,
    /// Unix epoch seconds when fetched from upstream.
    pub stored_at: u64,
    /// Unix epoch seconds when last served.
    pub last_access: u64,
}

impl CachedEntry {
    /// True when the entry is within its freshness window at `now`.
    #[must_use]
    pub fn is_fresh(&self, now: u64, policy: &ImageryPolicy) -> bool {
        let ttl = if self.status == 404 {
            policy.not_found_ttl_s
        } else {
            policy.fresh_s
        };
        now.saturating_sub(self.stored_at) < ttl
    }

    /// True when the entry has not been accessed within `inactive_s`.
    #[must_use]
    pub fn is_inactive(&self, now: u64, policy: &ImageryPolicy) -> bool {
        now.saturating_sub(self.last_access) > policy.inactive_s
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct DiskMeta {
    status: u16,
    stored_at: u64,
    last_access: u64,
    headers: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
struct IndexEntry {
    size: u64,
    last_access: u64,
    path: PathBuf,
}

#[derive(Debug, Default)]
struct DiskIndex {
    lru: BTreeSet<(u64, ImageryKey)>,
    entries: HashMap<ImageryKey, IndexEntry>,
    total_bytes: u64,
}

/// Shared by concurrent callers for one tile. Bound failure reuse even with continuous traffic.
pub type TileFlight = AsyncMutex<Option<(reqwest::StatusCode, std::time::Instant)>>;

/// Thread-safe, single-flight persistent + RAM imagery cache.
pub struct ImageryStore {
    policy: ImageryPolicy,
    ram: moka::sync::Cache<ImageryKey, CachedEntry>,
    disk: Mutex<DiskIndex>,
    locks: Mutex<HashMap<ImageryKey, Weak<TileFlight>>>,
}

impl ImageryStore {
    /// Build a new store, scanning `policy.dir` if configured so warm restarts keep their cache.
    pub fn open(policy: ImageryPolicy, ram_max_bytes: u64) -> io::Result<Self> {
        let ram = moka::sync::Cache::builder()
            .max_capacity(ram_max_bytes)
            .weigher(|_k: &ImageryKey, v: &CachedEntry| {
                u32::try_from(v.body.len().saturating_add(128)).unwrap_or(u32::MAX)
            })
            .build();
        let mut index = DiskIndex::default();
        if let Some(dir) = &policy.dir {
            fs::create_dir_all(dir)?;
            scan_disk_dir(dir, &mut index);
            evict_if_needed(&mut index, policy.disk_max_bytes);
        }
        Ok(Self {
            policy,
            ram,
            disk: Mutex::new(index),
            locks: Mutex::new(HashMap::new()),
        })
    }

    /// The configured policy.
    #[must_use]
    pub fn policy(&self) -> &ImageryPolicy {
        &self.policy
    }

    /// Acquire the per-key lock so concurrent misses for `(z, x, y)` make one upstream request.
    pub fn key_lock(&self, key: ImageryKey) -> Arc<TileFlight> {
        let mut map = lock(&self.locks);
        if let Some(existing) = map.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        if map.len() > 4096 {
            map.retain(|_, v| v.strong_count() > 0);
        }
        let mutex = Arc::new(AsyncMutex::new(None));
        map.insert(key, Arc::downgrade(&mutex));
        mutex
    }

    /// Lock-free async-safe RAM lookup for fresh tiles; avoids spawning a blocking task or
    /// touching the disk mutex on steady-state RAM hits.
    #[must_use]
    pub fn get_ram_if_fresh(&self, key: ImageryKey, now: u64) -> Option<CachedEntry> {
        let entry = self.ram.get(&key)?;
        if entry.is_inactive(now, &self.policy) {
            return None;
        }
        entry.is_fresh(now, &self.policy).then_some(entry)
    }

    /// Look up `key` in RAM first, then on disk. Returns `None` if absent or past inactivity expiry.
    #[must_use]
    pub fn get(&self, key: ImageryKey, now: u64) -> Option<CachedEntry> {
        if let Some(mut entry) = self.ram.get(&key) {
            if entry.is_inactive(now, &self.policy) {
                self.ram.invalidate(&key);
            } else {
                let stale_touch = now.saturating_sub(entry.last_access) >= 60;
                if stale_touch {
                    entry.last_access = now;
                    self.ram.insert(key, entry.clone());
                    self.touch_disk_index(key, now);
                }
                return Some(entry);
            }
        }
        let dir = self.policy.dir.as_ref()?;
        let path = tile_path(dir, key);
        let bytes = fs::read(&path).ok()?;
        let mut entry = decode_record(&bytes)?;
        if let Some(e) = lock(&self.disk).entries.get(&key) {
            entry.last_access = entry.last_access.max(e.last_access);
        }
        if entry.is_inactive(now, &self.policy) {
            let _ = fs::remove_file(&path);
            let mut idx = lock(&self.disk);
            if let Some(old) = idx.entries.remove(&key) {
                idx.lru.remove(&(old.last_access, key));
                idx.total_bytes = idx.total_bytes.saturating_sub(old.size);
            }
            return None;
        }
        entry.last_access = now;
        self.touch_disk_index(key, now);
        self.ram.insert(key, entry.clone());
        Some(entry)
    }

    /// Store `entry` in RAM and (if configured) atomically on disk, evicting LRU entries past budget.
    pub fn put(&self, key: ImageryKey, entry: CachedEntry) {
        self.ram.insert(key, entry.clone());
        let Some(dir) = &self.policy.dir else {
            return;
        };
        let Some(encoded) = encode_record(&entry) else {
            return;
        };
        let path = tile_path(dir, key);
        if let Some(parent) = path.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return;
        }
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("tmp.{}.{seq}", std::process::id()));
        if fs::write(&tmp, &encoded).is_err() {
            let _ = fs::remove_file(&tmp);
            return;
        }
        let mut idx = lock(&self.disk);
        if fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
            return;
        }
        let size = encoded.len() as u64;
        if let Some(old) = idx.entries.remove(&key) {
            idx.lru.remove(&(old.last_access, key));
            idx.total_bytes = idx.total_bytes.saturating_sub(old.size);
        }
        idx.lru.insert((entry.last_access, key));
        idx.entries.insert(
            key,
            IndexEntry {
                size,
                last_access: entry.last_access,
                path,
            },
        );
        idx.total_bytes = idx.total_bytes.saturating_add(size);
        evict_if_needed(&mut idx, self.policy.disk_max_bytes);
    }

    /// Current total bytes tracked on disk (for tests and diagnostics).
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        lock(&self.disk).total_bytes
    }

    fn touch_disk_index(&self, key: ImageryKey, now: u64) {
        let mut idx = lock(&self.disk);
        let Some(e) = idx.entries.get_mut(&key) else {
            return;
        };
        let previous = e.last_access;
        if now <= previous {
            return;
        }
        // Persist recency separately from the upstream freshness timestamp.
        if let Ok(file) = fs::File::options().write(true).open(&e.path) {
            let _ = file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(now));
        }
        e.last_access = now;
        idx.lru.remove(&(previous, key));
        idx.lru.insert((now, key));
    }
}

/// Current Unix epoch seconds.
#[must_use]
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tile_path(root: &Path, (z, x, y): ImageryKey) -> PathBuf {
    root.join(z.to_string())
        .join(x.to_string())
        .join(format!("{y}.rimg"))
}

fn parse_key_from_path(root: &Path, path: &Path) -> Option<ImageryKey> {
    let rel = path.strip_prefix(root).ok()?;
    let mut comps = rel.components();
    let z: u8 = comps.next()?.as_os_str().to_str()?.parse().ok()?;
    let x: u64 = comps.next()?.as_os_str().to_str()?.parse().ok()?;
    let file = comps.next()?.as_os_str().to_str()?;
    let y: u64 = file.strip_suffix(".rimg")?.parse().ok()?;
    Some((z, x, y))
}

fn scan_disk_dir(root: &Path, index: &mut DiskIndex) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for item in rd.flatten() {
            let path = item.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let Some(key) = parse_key_from_path(root, &path) else {
                continue;
            };
            let Ok(meta) = item.metadata() else {
                continue;
            };
            let size = meta.len();
            let last_access = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            index.lru.insert((last_access, key));
            index.entries.insert(
                key,
                IndexEntry {
                    size,
                    last_access,
                    path,
                },
            );
            index.total_bytes = index.total_bytes.saturating_add(size);
        }
    }
}

fn evict_if_needed(index: &mut DiskIndex, max_bytes: u64) {
    while index.total_bytes > max_bytes {
        let Some(&(at, key)) = index.lru.first() else {
            break;
        };
        if let Some(e) = index.entries.get(&key)
            && let Err(err) = fs::remove_file(&e.path)
            && err.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%err,"imagery eviction failed");
            break;
        }
        index.lru.remove(&(at, key));
        if let Some(removed) = index.entries.remove(&key) {
            index.total_bytes = index.total_bytes.saturating_sub(removed.size);
        }
    }
}

fn encode_record(entry: &CachedEntry) -> Option<Vec<u8>> {
    let headers: Vec<(String, String)> = entry
        .headers
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let meta = DiskMeta {
        status: entry.status,
        stored_at: entry.stored_at,
        last_access: entry.last_access,
        headers,
    };
    let meta_bytes = serde_json::to_vec(&meta).ok()?;
    let meta_len = u32::try_from(meta_bytes.len()).ok()?;
    let mut out = Vec::with_capacity(8 + meta_bytes.len() + entry.body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&meta_len.to_be_bytes());
    out.extend_from_slice(&meta_bytes);
    out.extend_from_slice(&entry.body);
    Some(out)
}

fn decode_record(raw: &[u8]) -> Option<CachedEntry> {
    if raw.len() < 8 || &raw[..4] != MAGIC {
        return None;
    }
    let meta_len = u32::from_be_bytes(raw[4..8].try_into().ok()?) as usize;
    let body_start = 8usize.checked_add(meta_len)?;
    if body_start > raw.len() {
        return None;
    }
    let meta: DiskMeta = serde_json::from_slice(&raw[8..body_start]).ok()?;
    let mut headers = HeaderMap::new();
    for (k, v) in meta.headers {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            headers.insert(name, val);
        }
    }
    Some(CachedEntry {
        status: meta.status,
        body: Bytes::copy_from_slice(&raw[body_start..]),
        headers,
        stored_at: meta.stored_at,
        last_access: meta.last_access,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_policy(dir: PathBuf, max_bytes: u64) -> ImageryPolicy {
        ImageryPolicy {
            dir: Some(dir),
            disk_max_bytes: max_bytes,
            fresh_s: 60,
            not_found_ttl_s: 30,
            inactive_s: 300,
        }
    }

    #[test]
    fn warm_restart_reads_persisted_tile_and_headers() {
        let tmp = tempfile::tempdir().unwrap();
        let policy = test_policy(tmp.path().to_path_buf(), 1024 * 1024);
        let mut headers = HeaderMap::new();
        headers.insert("etag", HeaderValue::from_static("\"abc\""));
        let entry = CachedEntry {
            status: 200,
            body: Bytes::from_static(b"jpeg-bytes"),
            headers,
            stored_at: 1000,
            last_access: 1000,
        };
        {
            let store = ImageryStore::open(policy.clone(), 1024 * 1024).unwrap();
            store.put((6, 10, 20), entry);
        }
        // New store simulates a pod restart with cold RAM.
        let restarted = ImageryStore::open(policy, 1024 * 1024).unwrap();
        let hit = restarted.get((6, 10, 20), 1010).unwrap();
        assert_eq!(hit.status, 200);
        assert_eq!(hit.body, Bytes::from_static(b"jpeg-bytes"));
        assert_eq!(hit.headers.get("etag").unwrap(), "\"abc\"");
    }

    #[test]
    fn restart_respects_recent_access_and_reduced_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let mut policy = test_policy(tmp.path().to_path_buf(), 10000);
        let store = ImageryStore::open(policy.clone(), 1024).unwrap();
        let now = unix_now();
        let key = (5, 1, 2);
        store.put(
            key,
            CachedEntry {
                status: 200,
                body: Bytes::from_static(b"jpg"),
                headers: HeaderMap::new(),
                stored_at: now,
                last_access: now,
            },
        );
        store.get(key, now + 250).unwrap();
        drop(store);
        let reopened = ImageryStore::open(policy.clone(), 1024).unwrap();
        let hit = reopened.get(key, now + 400).unwrap();
        assert_eq!(hit.stored_at, now);
        assert!(!hit.is_fresh(now + 400, &policy));
        drop(reopened);
        policy.disk_max_bytes = 1;
        let empty = ImageryStore::open(policy, 1024).unwrap();
        assert_eq!(empty.disk_bytes(), 0);
        assert!(!tile_path(tmp.path(), key).exists());
    }

    #[test]
    fn lru_eviction_keeps_disk_within_byte_budget() {
        let tmp = tempfile::tempdir().unwrap();
        // Each encoded record is ~120 bytes; cap at 260 bytes so at most 2 tiles fit.
        let store = ImageryStore::open(test_policy(tmp.path().to_path_buf(), 260), 0).unwrap();
        for (i, ts) in [(1u64, 100u64), (2, 200), (3, 300)] {
            store.put(
                (5, 1, i),
                CachedEntry {
                    status: 200,
                    body: Bytes::from(vec![b'x'; 40]),
                    headers: HeaderMap::new(),
                    stored_at: ts,
                    last_access: ts,
                },
            );
        }
        assert!(store.disk_bytes() <= 260);
        assert!(store.get((5, 1, 1), 305).is_none());
        assert!(store.get((5, 1, 2), 305).is_some());
        assert!(store.get((5, 1, 3), 305).is_some());
    }
}
