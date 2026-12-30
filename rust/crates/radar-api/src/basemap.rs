//! Basemap and static lanes that Caddy served before the port (spec 2.1 C1 to C6, 3.4, 3.5, 5.13).
//!
//! - `/tiles/*` radar tiles, from `TILE_DIR` (`ServeDir`, gzip precompressed, `immutable`). A tile
//!   missing from a complete pyramid is a cacheable empty 204, because empty tiles are never written.
//!   Packed buckets (`/tiles/packed/<layer>/<bucket>/...`) count as complete once their bucket file exists.
//! - `/tiles/satellite/{time}/{z}/{x}/{y}.png`: GOES imagery proxied from NASA GIBS (`satellite`).
//! - `/basemap/styles/*`, `/basemap/fonts/*`: static files under `BASEMAP_ROOT`.
//! - `/basemap/imagery/{z}/{x}/{y}.jpg`: USGS imagery proxy with a moka cache (Caddy did not cache).
//! - `/basemap/tiles/{z}/{x}/{y}.mvt`: vector tiles read straight from the `.pmtiles` archive.
//!   This replaces the go-pmtiles sidecar.
//!
//! Every static-lane response that is an error (status 400 or higher) is rewritten by
//! [`static_error_override`], as Caddy's `handle_errors` did: `Cache-Control: no-store` and a text
//! body `"{code} {reason}"`. The imagery `respond 404` is not an error in Caddy, so it is marked
//! to skip the rewrite.

use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use pmtiles::{AsyncBackend, AsyncPmTilesReader, BackendResponse, PmtError, PmtResult, TileCoord};
use tower::{ServiceBuilder, ServiceExt};
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::imagery_cache::{CachedEntry, unix_now};
use crate::respond;
use crate::state::AppState;
use crate::upstream;

/// Marker for responses that Caddy does not treat as errors (the imagery `respond 404`).
#[derive(Debug, Clone, Copy)]
pub struct NoErrorOverride;

/// Upstream response headers dropped before the imagery response is sent (Caddy `header_down -X`).
const DROPPED_UPSTREAM_HEADERS: [&str; 4] = ["cache-control", "set-cookie", "x-cache", "via"];

/// Only these upstream headers are forwarded to the client (content metadata).
const FORWARDED_UPSTREAM_HEADERS: [&str; 3] = ["content-type", "etag", "last-modified"];

const IMAGERY_CC: &str = "public, max-age=604800";
const TILE_CC: &str = "public, max-age=86400, immutable";

/// Files at a pyramid's root that say every tile is in place: the `radar_tiler::marker` completion
/// markers, and the bucket file of a packed bucket (`radar_tiler::packed::BUCKET_FILE`).
const PYRAMID_COMPLETE_FILES: [&str; 3] = [
    ".render-complete-v2.json",
    ".render-complete.json",
    ".packed-bucket-v1.json",
];
const USGS_TILE_PATH: &str = "/arcgis/rest/services/USGSImageryOnly/MapServer/tile";

/// A 404 with an empty body and no headers (Caddy's `respond 404` in C5).
/// The imagery 404: no body and no `Cache-Control` (spec 5.13). Shared with the fallback.
pub(crate) fn bare_404() -> Response {
    let mut resp = StatusCode::NOT_FOUND.into_response();
    resp.extensions_mut().insert(NoErrorOverride);
    resp
}

/// Error override for the static lane (spec 3.5). Passes through responses marked [`NoErrorOverride`].
pub async fn static_error_override(req: Request, next: Next) -> Response {
    let resp = next.run(req).await;
    let status = resp.status();
    if (status.is_client_error() || status.is_server_error())
        && resp.extensions().get::<NoErrorOverride>().is_none()
    {
        return respond::caddy_error(status);
    }
    resp
}

/// An empty tile: 204 with the tile cache headers, so the CDN and browsers keep it like any tile.
fn empty_tile() -> Response {
    empty_tile_with(TILE_CC)
}

/// An empty 204 tile with `cc` as its `Cache-Control`.
fn empty_tile_with(cc: &'static str) -> Response {
    (
        StatusCode::NO_CONTENT,
        [
            (header::CACHE_CONTROL, cc),
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        ],
    )
        .into_response()
}

/// Parse a `/{pyramid...}/{z}/{x}/{y}.png` tile path (relative to `TILE_DIR`, percent-decoded)
/// into `(pyramid_rel, z, x, y)`, or `None` for any other shape or unsafe segment.
fn parse_tile_path(rel: &str) -> Option<(String, u32, u32, u32)> {
    let decoded = percent_encoding::percent_decode_str(rel)
        .decode_utf8()
        .ok()?;
    let segments: Vec<&str> = decoded.trim_start_matches('/').split('/').collect();
    let [pyramid @ .., z, x, y] = segments.as_slice() else {
        return None;
    };
    let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let y = y.strip_suffix(".png")?;
    if pyramid.is_empty() || ![*z, *x, y].into_iter().all(numeric) {
        return None;
    }
    let unsafe_segment =
        |s: &&str| s.is_empty() || *s == "." || *s == ".." || s.contains(['\\', '\0']);
    if pyramid.iter().any(unsafe_segment) {
        return None;
    }
    let z_u: u32 = z.parse().ok()?;
    let x_u: u32 = x.parse().ok()?;
    let y_u: u32 = y.parse().ok()?;
    Some((pyramid.join("/"), z_u, x_u, y_u))
}

/// The pyramid root of a `/{pyramid...}/{z}/{x}/{y}.png` tile path (relative to `TILE_DIR`, percent-
/// decoded), or `None` for any other shape or an unsafe segment.
fn pyramid_root(rel: &str) -> Option<PathBuf> {
    let (pyramid, _, _, _) = parse_tile_path(rel)?;
    Some(pyramid.split('/').collect())
}

async fn in_complete_pyramid(
    cache: &moka::sync::Cache<String, bool>,
    root: &FsPath,
    rel: &str,
) -> bool {
    let Some(pyramid) = pyramid_root(rel) else {
        return false;
    };
    let cache_key = pyramid.to_string_lossy().into_owned();
    if cache.get(&cache_key) == Some(true) {
        return true;
    }
    for marker in PYRAMID_COMPLETE_FILES {
        if tokio::fs::try_exists(root.join(&pyramid).join(marker))
            .await
            .unwrap_or(false)
        {
            cache.insert(cache_key, true);
            return true;
        }
    }
    false
}

fn valid_packed_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 32
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A packed bucket's `.bucket.json`, as the tile route needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PackedMetaEntry {
    /// Per-slot `.sNN.rts` bundles: bucket generation `v` and the generation each slot was written in.
    Rts1 { v: u64, gens: Vec<u64> },
    /// A legacy `.rtb` bundle.
    Legacy,
    /// No metadata object yet: try the legacy bundle, and look again soon.
    Missing,
}

fn parse_packed_meta(bytes: &[u8]) -> Result<PackedMetaEntry, String> {
    let doc: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|e| format!("corrupt packed bucket metadata: {e}"))?;
    if doc.get("format").and_then(serde_json::Value::as_str) == Some("rts1") {
        let slots = doc
            .get("slots")
            .and_then(serde_json::Value::as_array)
            .map(|s| s.len())
            .ok_or_else(|| "packed bucket metadata missing slots".to_string())?;
        let v = doc
            .get("v")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "packed bucket metadata missing v".to_string())?;
        let gens = doc
            .get("gens")
            .and_then(serde_json::Value::as_array)
            .and_then(|g| {
                g.iter()
                    .map(serde_json::Value::as_u64)
                    .collect::<Option<Vec<_>>>()
            })
            .filter(|g| g.len() == slots)
            .unwrap_or_else(|| vec![v; slots]);
        Ok(PackedMetaEntry::Rts1 { v, gens })
    } else {
        Ok(PackedMetaEntry::Legacy)
    }
}

fn encode_packed_rgb8(data: &[u8], width: usize, height: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("packed png header: {e}"))?;
    writer
        .write_image_data(data)
        .map_err(|e| format!("packed png write: {e}"))?;
    writer
        .finish()
        .map_err(|e| format!("packed png finish: {e}"))?;
    Ok(out)
}

/// `Cache-Control` of a packed tile fetched without `?v=`: the bucket can still gain slots.
const LIVE_PACKED_CC: &str = "public, max-age=10";
/// How long a missing `.bucket.json` is remembered before the next lookup.
const PACKED_META_MISSING_TTL: Duration = Duration::from_secs(5);

/// Shares of `TILE_CACHE_MAX_BYTES` per cache, in percent; they add up to 100.
const BUDGET_RTB_PCT: u64 = 40;
const BUDGET_RTB_LIVE_PCT: u64 = 5;
const BUDGET_SLOTS_PCT: u64 = 35;
const BUDGET_ASSEMBLED_PCT: u64 = 15;
const BUDGET_ASSEMBLED_LIVE_PCT: u64 = 5;

fn budget_share(max_bytes: u64, pct: u64) -> u64 {
    (max_bytes / 100 * pct).max(1024 * 1024)
}

/// Outcome of looking up a single tile image without turning empty tiles into HTTP 204.
pub(crate) enum TileLookup {
    Png { bytes: Bytes, cc: &'static str },
    EmptyInCompletePyramid { cc: &'static str },
    NotFound,
    BadGateway,
}

/// Shared tile lookup handle used by `/tiles/*` and the RainViewer compatibility adapter.
#[derive(Clone)]
pub(crate) struct TileFetcher {
    tile_root: Arc<PathBuf>,
    s3_cache: S3TileCache,
    complete_cache: moka::sync::Cache<String, bool>,
}

impl TileFetcher {
    pub(crate) fn new(tile_dir: PathBuf) -> Self {
        Self {
            tile_root: Arc::new(tile_dir),
            s3_cache: S3TileCache::new(),
            complete_cache: moka::sync::Cache::builder()
                .max_capacity(4096)
                .time_to_live(Duration::from_secs(15))
                .build(),
        }
    }

    pub(crate) async fn lookup(&self, rel: &str, query: Option<&str>) -> TileLookup {
        if crate::replays::is_private_tile_path(rel) {
            return TileLookup::NotFound;
        }
        if let Some(s3) = radar_core::object_store::global().filter(|s| s.read_tiles_s3()) {
            return self.s3_cache.lookup(s3, rel, query).await;
        }
        let Some((pyramid_rel, z, x, y)) = parse_tile_path(rel) else {
            return TileLookup::NotFound;
        };
        let mut path = self.tile_root.as_ref().clone();
        for seg in pyramid_rel.split('/') {
            path.push(seg);
        }
        path.push(z.to_string());
        path.push(x.to_string());
        path.push(format!("{y}.png"));
        match tokio::fs::read(&path).await {
            Ok(data) => TileLookup::Png {
                bytes: Bytes::from(data),
                cc: TILE_CC,
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if in_complete_pyramid(&self.complete_cache, &self.tile_root, rel).await {
                    TileLookup::EmptyInCompletePyramid { cc: TILE_CC }
                } else {
                    TileLookup::NotFound
                }
            }
            Err(err) => {
                tracing::warn!(rel, err = %err, "local_tile_read_failed");
                TileLookup::BadGateway
            }
        }
    }
}

/// Byte-weighted singleflight cache of S3 `RTB1`/`RTS1` tile bundles for `/tiles/*`.
#[derive(Clone)]
struct S3TileCache {
    /// Immutable pyramids and `?v=<n>`-qualified legacy packed buckets (30-min TTL).
    immutable: moka::future::Cache<String, Arc<radar_core::tile_bundle::TileBundle>>,
    /// Unversioned legacy packed bucket requests (short 5 s TTL so new slots appear promptly).
    packed_live: moka::future::Cache<String, Arc<radar_core::tile_bundle::TileBundle>>,
    /// `RTS1` slot bundles keyed by slot object and bucket generation.
    slot_bundles: moka::future::Cache<String, Arc<radar_core::tile_bundle::SlotBundle>>,
    /// Found `.bucket.json` metadata (`?v=<n>` 30-min vs unversioned 5 s TTL).
    packed_meta_imm: moka::future::Cache<String, PackedMetaEntry>,
    packed_meta_live: moka::future::Cache<String, PackedMetaEntry>,
    /// Missing `.bucket.json` lookups, remembered briefly so a later publish shows up.
    packed_meta_missing: moka::sync::Cache<String, ()>,
    /// Assembled RGB8 packed PNG tiles keyed by bucket generation (`None` = empty 204).
    assembled_imm: moka::future::Cache<String, Option<bytes::Bytes>>,
    assembled_live: moka::future::Cache<String, Option<bytes::Bytes>>,
    /// Short negative cache for 404 S3 bundle lookups so missing pyramids don't stampede RustFS.
    not_found: moka::sync::Cache<String, ()>,
    /// Bounds concurrent atlas assembly, each of which holds up to two full atlases.
    assembly: Arc<tokio::sync::Semaphore>,
}

impl S3TileCache {
    fn new() -> Self {
        let max_bytes = std::env::var("TILE_CACHE_MAX_BYTES")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&n| n >= 1024 * 1024)
            .unwrap_or(256 * 1024 * 1024);
        Self::with_budget(max_bytes)
    }

    /// Caches that together hold at most about `max_bytes` of tile data.
    fn with_budget(max_bytes: u64) -> Self {
        Self::with_budget_and_miss_ttl(max_bytes, PACKED_META_MISSING_TTL)
    }

    fn with_budget_and_miss_ttl(max_bytes: u64, miss_ttl: Duration) -> Self {
        let weigh_rtb = |_k: &String, v: &Arc<radar_core::tile_bundle::TileBundle>| {
            u32::try_from(v.byte_len()).unwrap_or(u32::MAX)
        };
        let weigh_rts = |_k: &String, v: &Arc<radar_core::tile_bundle::SlotBundle>| {
            u32::try_from(v.byte_len()).unwrap_or(u32::MAX)
        };
        let weigh_tile = |_k: &String, v: &Option<bytes::Bytes>| {
            v.as_ref()
                .map_or(64, |b| u32::try_from(b.len()).unwrap_or(u32::MAX))
        };
        let assemblers = std::thread::available_parallelism()
            .map_or(2, std::num::NonZeroUsize::get)
            .clamp(1, 4);
        Self {
            immutable: moka::future::Cache::builder()
                .max_capacity(budget_share(max_bytes, BUDGET_RTB_PCT))
                .weigher(weigh_rtb)
                .time_to_live(Duration::from_secs(1800))
                .build(),
            packed_live: moka::future::Cache::builder()
                .max_capacity(budget_share(max_bytes, BUDGET_RTB_LIVE_PCT))
                .weigher(weigh_rtb)
                .time_to_live(Duration::from_secs(5))
                .build(),
            slot_bundles: moka::future::Cache::builder()
                .max_capacity(budget_share(max_bytes, BUDGET_SLOTS_PCT))
                .weigher(weigh_rts)
                .time_to_live(Duration::from_secs(1800))
                .build(),
            packed_meta_imm: moka::future::Cache::builder()
                .max_capacity(4096)
                .time_to_live(Duration::from_secs(1800))
                .build(),
            packed_meta_live: moka::future::Cache::builder()
                .max_capacity(4096)
                .time_to_live(Duration::from_secs(5))
                .build(),
            packed_meta_missing: moka::sync::Cache::builder()
                .max_capacity(4096)
                .time_to_live(miss_ttl)
                .build(),
            assembled_imm: moka::future::Cache::builder()
                .max_capacity(budget_share(max_bytes, BUDGET_ASSEMBLED_PCT))
                .weigher(weigh_tile)
                .time_to_live(Duration::from_secs(1800))
                .build(),
            assembled_live: moka::future::Cache::builder()
                .max_capacity(budget_share(max_bytes, BUDGET_ASSEMBLED_LIVE_PCT))
                .weigher(weigh_tile)
                .time_to_live(Duration::from_secs(5))
                .build(),
            not_found: moka::sync::Cache::builder()
                .max_capacity(4096)
                .time_to_live(Duration::from_secs(5))
                .build(),
            assembly: Arc::new(tokio::sync::Semaphore::new(assemblers)),
        }
    }

    async fn get_packed_meta(
        &self,
        s3: &'static radar_core::object_store::S3Store,
        pyramid_rel: &str,
        version: Option<&str>,
    ) -> Result<PackedMetaEntry, String> {
        let meta_key = radar_core::object_store::packed_bucket_meta_key_for_rel(pyramid_rel);
        if self.packed_meta_missing.contains_key(&meta_key) {
            return Ok(PackedMetaEntry::Missing);
        }
        let (cache, cache_key) = match version {
            Some(v) => (&self.packed_meta_imm, format!("{meta_key}?v={v}")),
            None => (&self.packed_meta_live, meta_key.clone()),
        };
        let key_for_fetch = meta_key.clone();
        let entry = cache
            .try_get_with(cache_key.clone(), async move {
                match s3.get(&key_for_fetch).await {
                    Ok(Some(bytes)) => parse_packed_meta(&bytes),
                    Ok(None) => Ok(PackedMetaEntry::Missing),
                    Err(e) => Err(format!("s3 meta get failed: {e}")),
                }
            })
            .await
            .map_err(|e| (*e).clone())?;
        let stale = match &entry {
            PackedMetaEntry::Missing => true,
            PackedMetaEntry::Rts1 { v, .. } => older_than_requested(*v, version),
            PackedMetaEntry::Legacy => false,
        };
        if stale {
            // Never keep a miss or an older generation under a versioned key for 30 minutes.
            cache.invalidate(&cache_key).await;
            if entry == PackedMetaEntry::Missing {
                self.packed_meta_missing.insert(meta_key, ());
            }
        }
        Ok(entry)
    }

    async fn get_slot_bundle(
        &self,
        s3: &'static radar_core::object_store::S3Store,
        pyramid_rel: &str,
        slot: usize,
        generation: u64,
    ) -> Result<Arc<radar_core::tile_bundle::SlotBundle>, String> {
        let slot_key = radar_core::object_store::packed_slot_key_for_rel(pyramid_rel, slot);
        let cache_key = format!("{slot_key}@{generation}");
        self.slot_bundles
            .try_get_with(cache_key, async move {
                let raw = s3
                    .get(&slot_key)
                    .await
                    .map_err(|e| format!("s3 slot get failed: {e}"))?
                    .ok_or_else(|| "slot_not_found".to_string())?;
                let sb = radar_core::tile_bundle::SlotBundle::parse_vec(raw)
                    .map_err(|e| format!("corrupt slot bundle: {e}"))?;
                Ok::<_, String>(Arc::new(sb))
            })
            .await
            .map_err(|e| (*e).clone())
    }

    #[allow(clippy::too_many_arguments)]
    async fn lookup_rts1(
        &self,
        s3: &'static radar_core::object_store::S3Store,
        rel: &str,
        pyramid_rel: &str,
        (z, x, y): (u32, u32, u32),
        generation: u64,
        gens: Vec<u64>,
        version: Option<&str>,
    ) -> TileLookup {
        let cc = packed_cache_control(version);
        let slots = gens.len();
        if slots == 0 {
            return TileLookup::EmptyInCompletePyramid { cc };
        }
        let tile_key = format!("{pyramid_rel}/{z}/{x}/{y}.png@{generation}");
        let cache = if version.is_some() {
            &self.assembled_imm
        } else {
            &self.assembled_live
        };
        let this = self.clone();
        let pyramid_owned = pyramid_rel.to_owned();
        let assembled = cache
            .try_get_with(tile_key, async move {
                let bundles = futures_util::future::try_join_all(
                    (gens.iter().enumerate())
                        .map(|(slot, &g)| this.get_slot_bundle(s3, &pyramid_owned, slot, g)),
                )
                .await?;
                let _permit = this
                    .assembly
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|e| format!("packed assembly closed: {e}"))?;
                tokio::task::spawn_blocking(move || assemble_rts1(&bundles, slots, (z, x, y)))
                    .await
                    .map_err(|e| format!("packed assemble task: {e}"))?
            })
            .await;

        match assembled {
            Ok(Some(png)) => TileLookup::Png { bytes: png, cc },
            Ok(None) => TileLookup::EmptyInCompletePyramid { cc },
            Err(err) if err.as_str() == "slot_not_found" => TileLookup::NotFound,
            Err(err) => {
                tracing::warn!(rel, err = %err, "s3_rts1_tile_assemble_failed");
                TileLookup::BadGateway
            }
        }
    }

    async fn lookup(
        &self,
        s3: &'static radar_core::object_store::S3Store,
        rel: &str,
        query: Option<&str>,
    ) -> TileLookup {
        let Some((pyramid_rel, z, x, y)) = parse_tile_path(rel) else {
            return TileLookup::NotFound;
        };
        let is_packed = pyramid_rel.starts_with("packed/");
        let version = is_packed
            .then(|| {
                query.and_then(|q| {
                    q.split('&')
                        .find_map(|p| p.strip_prefix("v="))
                        .filter(|v| valid_packed_version(v))
                })
            })
            .flatten();
        if is_packed {
            match self.get_packed_meta(s3, &pyramid_rel, version).await {
                Ok(PackedMetaEntry::Rts1 { v, gens }) => {
                    let version = version.filter(|_| !older_than_requested(v, version));
                    return self
                        .lookup_rts1(s3, rel, &pyramid_rel, (z, x, y), v, gens, version)
                        .await;
                }
                Ok(PackedMetaEntry::Legacy | PackedMetaEntry::Missing) => {}
                Err(err) => {
                    tracing::warn!(rel, err = %err, "s3_packed_meta_fetch_failed");
                    return TileLookup::BadGateway;
                }
            }
        }
        let cc = if is_packed {
            packed_cache_control(version)
        } else {
            TILE_CC
        };
        let s3_key = radar_core::object_store::tile_bundle_key_for_rel(&pyramid_rel);
        let (cache, cache_key) = if is_packed && version.is_none() {
            (&self.packed_live, s3_key.clone())
        } else if let Some(v) = version {
            (&self.immutable, format!("{s3_key}?v={v}"))
        } else {
            (&self.immutable, s3_key.clone())
        };

        if self.not_found.contains_key(&s3_key) {
            return TileLookup::NotFound;
        }

        let nf_cache = self.not_found.clone();
        let s3_key_for_fetch = s3_key.clone();
        let fetched = cache
            .try_get_with(cache_key, async move {
                let raw = s3
                    .get(&s3_key_for_fetch)
                    .await
                    .map_err(|e| format!("s3 get failed: {e}"))?
                    .ok_or_else(|| {
                        nf_cache.insert(s3_key_for_fetch, ());
                        "not_found".to_string()
                    })?;
                let bundle = radar_core::tile_bundle::TileBundle::parse_vec(raw)
                    .map_err(|e| format!("corrupt tile bundle: {e}"))?;
                Ok::<_, String>(Arc::new(bundle))
            })
            .await;

        match fetched {
            Ok(bundle) => match bundle.get(z, x, y) {
                Some(png) => TileLookup::Png { bytes: png, cc },
                None => TileLookup::EmptyInCompletePyramid { cc },
            },
            Err(err) if err.as_str() == "not_found" => TileLookup::NotFound,
            Err(err) => {
                tracing::warn!(rel, err = %err, "s3_tile_bundle_fetch_failed");
                TileLookup::BadGateway
            }
        }
    }

    async fn serve(
        &self,
        s3: &'static radar_core::object_store::S3Store,
        rel: &str,
        query: Option<&str>,
    ) -> Response {
        match crate::traces::dependency("Tile lookup", self.lookup(s3, rel, query), |v| {
            matches!(v, TileLookup::BadGateway)
        })
        .await
        {
            TileLookup::Png { bytes, cc } => png_tile(bytes, cc),
            TileLookup::EmptyInCompletePyramid { cc } => empty_tile_with(cc),
            TileLookup::NotFound => StatusCode::NOT_FOUND.into_response(),
            TileLookup::BadGateway => StatusCode::BAD_GATEWAY.into_response(),
        }
    }
}

/// True when bucket generation `v` is older than the `?v=` generation the URL asks for.
fn older_than_requested(v: u64, version: Option<&str>) -> bool {
    version
        .and_then(|w| w.parse::<u64>().ok())
        .is_some_and(|wanted| v < wanted)
}

/// Immutable caching only for `?v=`-qualified packed URLs; a bare bucket URL can still change.
fn packed_cache_control(version: Option<&str>) -> &'static str {
    if version.is_some() {
        TILE_CC
    } else {
        LIVE_PACKED_CC
    }
}

fn png_tile(png: impl Into<axum::body::Body>, cc: &'static str) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, cc),
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        ],
        png.into(),
    )
        .into_response()
}

/// Build the RGB8 atlas of one tile from its slot bundles; `None` when every slot is empty.
fn assemble_rts1(
    bundles: &[Arc<radar_core::tile_bundle::SlotBundle>],
    slots: usize,
    (z, x, y): (u32, u32, u32),
) -> Result<Option<bytes::Bytes>, String> {
    let tile_size = bundles[0].tile_size() as usize;
    let mut atlas: Option<Vec<u8>> = None;
    let (w, h) = radar_core::tile_bundle::packed_atlas_dims(slots, tile_size);
    for (slot, sb) in bundles.iter().enumerate() {
        let Some(plane) = sb
            .get_plane(z, x, y)
            .map_err(|e| format!("corrupt slot plane: {e}"))?
        else {
            continue;
        };
        let atlas = atlas.get_or_insert_with(|| vec![0u8; w * h * 3]);
        let (x0, y0, channel) = radar_core::tile_bundle::packed_slot_position(slot, tile_size);
        radar_core::tile_bundle::write_packed_plane(atlas, w, x0, y0, channel, tile_size, &plane);
    }
    let Some(atlas) = atlas else {
        return Ok(None);
    };
    Ok(Some(bytes::Bytes::from(encode_packed_rgb8(&atlas, w, h)?)))
}

/// The static lane router: radar tiles, basemap styles and fonts, imagery, and vector tiles.
pub(crate) fn static_router(
    tile_dir: PathBuf,
    basemap_root: PathBuf,
    fetcher: TileFetcher,
) -> Router<AppState> {
    let with_headers = |cc: &'static str| {
        ServiceBuilder::new()
            .layer(SetResponseHeaderLayer::overriding(
                header::CACHE_CONTROL,
                HeaderValue::from_static(cc),
            ))
            .layer(SetResponseHeaderLayer::overriding(
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            ))
    };
    let serve_png_tiles = with_headers(TILE_CC).service(ServeDir::new(&tile_dir));
    let serve_other_tiles =
        with_headers(TILE_CC).service(ServeDir::new(&tile_dir).precompressed_gzip());
    let tile_root = Arc::clone(&fetcher.tile_root);
    let s3_cache = fetcher.s3_cache.clone();
    let complete_cache = fetcher.complete_cache.clone();
    let tiles = tower::service_fn(move |req: Request| {
        let serve = if req.uri().path().ends_with(".png") {
            serve_png_tiles.clone()
        } else {
            serve_other_tiles.clone()
        };
        let root = Arc::clone(&tile_root);
        let s3_cache = s3_cache.clone();
        let complete_cache = complete_cache.clone();
        async move {
            let rel = req.uri().path().to_owned();
            let query = req.uri().query().map(str::to_owned);
            if crate::replays::is_private_tile_path(&rel) {
                return Ok(StatusCode::NOT_FOUND.into_response());
            }
            if let Some(s3) = radar_core::object_store::global().filter(|s| s.read_tiles_s3()) {
                return Ok::<_, Infallible>(s3_cache.serve(s3, &rel, query.as_deref()).await);
            }
            let live_packed = rel.starts_with("/packed/")
                && !query
                    .as_deref()
                    .is_some_and(|q| q.split('&').any(|p| p.starts_with("v=")));
            let mut resp =
                crate::traces::dependency("Static file", serve.oneshot(req), Result::is_err)
                    .await?
                    .into_response();
            if resp.status() == StatusCode::NOT_FOUND
                && in_complete_pyramid(&complete_cache, &root, &rel).await
            {
                resp = empty_tile();
            }
            if live_packed && resp.status().is_success() {
                resp.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static(LIVE_PACKED_CC),
                );
            }
            Ok::<_, Infallible>(resp)
        }
    });
    let styles = with_headers("public, max-age=3600")
        .service(ServeDir::new(basemap_root.join("styles")).precompressed_gzip());
    let fonts = with_headers("public, max-age=604800")
        .service(ServeDir::new(basemap_root.join("fonts")).precompressed_gzip());
    Router::new()
        .nest_service("/tiles", tiles)
        .nest_service("/basemap/styles", styles)
        .nest_service("/basemap/fonts", fonts)
        // Paths that do not fit this pattern fall through to `edge::unmatched`, which returns the
        // same bare 404 for the `/basemap/imagery/` prefix (axum rejects a catch-all here).
        .route(
            "/tiles/satellite/{time}/{z}/{x}/{ypng}",
            get(crate::satellite::get_tile),
        )
        .route(
            "/tiles/radar-na/{time}/{z}/{x}/{ypng}",
            get(crate::north_america_radar::get_radar_na_tile),
        )
        .route(
            "/tiles/precip-sat/{time}/{z}/{x}/{ypng}",
            get(crate::north_america_radar::get_precip_sat_tile),
        )
        .route(
            "/tiles/archive/radar/{time}/{z}/{x}/{ypng}",
            get(crate::archive::get_radar_archive_tile),
        )
        .route(
            "/tiles/archive/satellite/{time}/{z}/{x}/{ypng}",
            get(crate::archive::get_satellite_archive_tile),
        )
        .route("/basemap/imagery/{z}/{x}/{yjpg}", get(get_imagery))
        .route(
            "/replays/{id}/{revision}/tiles/{layer}/{palette}/{path}/{z}/{x}/{ypng}",
            get(crate::replays::get_tile),
        )
        .route("/basemap/tiles/{z}/{x}/{ymvt}", get(get_vector_tile))
}

/// The Caddy imagery regexp `^/basemap/imagery/([0-9]|1[0-6])/([0-9]+)/([0-9]+)\.jpg$` on the
/// three captured parts. `z` is one digit or 10 to 16 (no leading zeros).
#[must_use]
pub fn imagery_parts(z: &str, x: &str, yjpg: &str) -> Option<(u8, String, String)> {
    let y = yjpg.strip_suffix(".jpg")?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(z) || (z.len() > 1 && z.starts_with('0')) {
        return None;
    }
    let zoom: u8 = z.parse().ok().filter(|v| *v <= 16)?;
    if !digits(x) || !digits(y) {
        return None;
    }
    Some((zoom, x.to_string(), y.to_string()))
}

fn copy_upstream_headers(upstream_headers: &HeaderMap, out: &mut HeaderMap) {
    for name in FORWARDED_UPSTREAM_HEADERS {
        if DROPPED_UPSTREAM_HEADERS.contains(&name) {
            continue;
        }
        if let Some(value) = upstream_headers.get(name)
            && let Ok(header_name) = HeaderName::from_bytes(name.as_bytes())
        {
            out.insert(header_name, value.clone());
        }
    }
}

/// The upstream headers the imagery proxy keeps (`ETag`, `Last-Modified`, content type), as a
/// map that is stored with the cached tile.
fn forwarded_headers(upstream: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    copy_upstream_headers(upstream, &mut out);
    out
}

/// The imagery 200: the tile bytes, the forwarded upstream headers, the fixed cache policy and CORS.
fn image_response(bytes: Bytes, forwarded: &HeaderMap) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    copy_upstream_headers(forwarded, &mut headers);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(IMAGERY_CC));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    (StatusCode::OK, headers, bytes).into_response()
}

/// `GET /basemap/imagery/{z}/{x}/{y}.jpg`: the USGS ArcGIS tile, rewritten to z/y/x order.
pub async fn get_imagery(
    State(state): State<AppState>,
    Path((z, x, yjpg)): Path<(String, String, String)>,
) -> Response {
    let Some((zoom, x, y)) = imagery_parts(&z, &x, &yjpg) else {
        return bare_404();
    };
    let (Ok(xn), Ok(yn)) = (x.parse::<u64>(), y.parse::<u64>()) else {
        return bare_404();
    };
    let max_coord = 1u64 << zoom;
    if xn >= max_coord || yn >= max_coord {
        return bare_404();
    }
    let key = (zoom, xn, yn);
    let now = unix_now();
    if let Some(hit) = state.imagery_cache.get_ram_if_fresh(key, now) {
        return cached_imagery_response(hit);
    }
    // Serialize misses/disk reads per tile, including inactivity expiry.
    let key_lock = state.imagery_cache.key_lock(key);
    let mut failure = key_lock.lock().await;
    let reader = state.clone();
    let stale = match tokio::task::spawn_blocking(move || reader.imagery_cache.get(key, now)).await
    {
        Ok(Some(hit)) if hit.is_fresh(now, state.imagery_cache.policy()) => {
            return cached_imagery_response(hit);
        }
        Ok(other) => other,
        Err(_) => return respond::caddy_error(StatusCode::INTERNAL_SERVER_ERROR),
    };
    // The weak lock disappears after the last waiter, so later requests can retry.
    if let Some((status, at)) = *failure
        && at.elapsed() < Duration::from_secs(2)
    {
        return stale
            .filter(|hit| hit.status == 200)
            .map_or_else(|| respond::caddy_error(status), cached_imagery_response);
    }

    *failure = None;
    let url = format!(
        "{}{}/{zoom}/{y}/{x}",
        state.config.usgs_imagery_base, USGS_TILE_PATH
    );
    let fetched = upstream::get(
        "Basemap imagery",
        &state.http,
        &url,
        &[],
        &[],
        Duration::from_secs(30),
    )
    .await;
    match fetched {
        Ok(f) if f.is_success() => {
            let forwarded = forwarded_headers(&f.headers);
            let entry = CachedEntry {
                status: 200,
                body: f.body.clone(),
                headers: forwarded.clone(),
                stored_at: now,
                last_access: now,
            };
            if let Err(err) =
                tokio::task::spawn_blocking(move || state.imagery_cache.put(key, entry)).await
            {
                tracing::warn!(%err, "imagery cache write failed");
            }
            image_response(f.body, &forwarded)
        }
        Ok(f) if f.status == StatusCode::NOT_FOUND => {
            let entry = CachedEntry {
                status: 404,
                body: Bytes::new(),
                headers: HeaderMap::new(),
                stored_at: now,
                last_access: now,
            };
            if let Err(err) =
                tokio::task::spawn_blocking(move || state.imagery_cache.put(key, entry)).await
            {
                tracing::warn!(%err, "imagery cache write failed");
            }
            respond::caddy_error(StatusCode::NOT_FOUND)
        }
        Ok(f) => {
            *failure = Some((f.status, std::time::Instant::now()));
            // Stale-on-error: serve the stale cached 200 tile if USGS returned 5xx/error.
            if let Some(hit) = stale
                && hit.status == 200
            {
                return image_response(hit.body, &hit.headers);
            }
            respond::caddy_error(f.status)
        }
        Err(_) => {
            *failure = Some((StatusCode::BAD_GATEWAY, std::time::Instant::now()));
            // Stale-on-error: serve the stale cached 200 tile if USGS is unreachable.
            if let Some(hit) = stale
                && hit.status == 200
            {
                return image_response(hit.body, &hit.headers);
            }
            respond::caddy_error(StatusCode::BAD_GATEWAY)
        }
    }
}

fn cached_imagery_response(hit: CachedEntry) -> Response {
    if hit.status == 404 {
        respond::caddy_error(StatusCode::NOT_FOUND)
    } else {
        image_response(hit.body, &hit.headers)
    }
}

/// A positioned-read backend for the basemap archive (F6).
///
/// The archive is never memory-mapped. A mapping of a file that is later rewritten or truncated in place
/// raises SIGBUS and kills the whole API process. Here a read past the current end of the file returns fewer
/// bytes or an I/O error, and the reader turns that into a 500 for that one request.
pub struct FileBackend {
    file: Arc<std::fs::File>,
    /// Length at open. Reads are clamped to it, so one open reader sees one consistent size.
    len: u64,
}

impl FileBackend {
    /// Open `path` for positioned reads.
    ///
    /// # Errors
    /// Fails when the file cannot be opened or stat'ed.
    pub fn open(path: &FsPath) -> io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self {
            file: Arc::new(file),
            len,
        })
    }

    /// The identity of the open file (from the descriptor, not the path).
    fn identity(&self) -> io::Result<FileIdentity> {
        Ok(FileIdentity::of(&self.file.metadata()?))
    }
}

/// Read up to `length` bytes at `offset`, clamped to the snapshot length `len`. An offset past `len` is an error,
/// as in the mmap backend.
fn read_at(
    file: &std::fs::File,
    len: u64,
    offset: usize,
    length: usize,
) -> io::Result<bytes::Bytes> {
    use std::os::unix::fs::FileExt;
    let offset = offset as u64;
    if offset > len {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    let want = usize::try_from((length as u64).min(len - offset)).unwrap_or(usize::MAX);
    let mut buf = vec![0u8; want];
    let mut filled = 0usize;
    while filled < want {
        match file.read_at(&mut buf[filled..], offset + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    buf.truncate(filled);
    Ok(bytes::Bytes::from(buf))
}

impl AsyncBackend for FileBackend {
    fn read(
        &self,
        offset: usize,
        length: usize,
    ) -> impl Future<Output = PmtResult<BackendResponse>> + Send {
        let file = Arc::clone(&self.file);
        let len = self.len;
        async move {
            // A blocking pool thread does the pread, so a slow disk does not park a runtime worker (F5).
            match tokio::task::spawn_blocking(move || read_at(&file, len, offset, length)).await {
                Ok(Ok(bytes)) => Ok(BackendResponse::new(bytes)),
                Ok(Err(err)) => Err(PmtError::Reading(err)),
                Err(join) => Err(PmtError::Reading(io::Error::other(join))),
            }
        }
    }
}

/// Inode, size and mtime of the archive file. A replacement by rename changes the inode. An in-place rewrite
/// changes the size or mtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileIdentity {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: i64,
    mtime_nsec: i64,
}

impl FileIdentity {
    fn of(meta: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            dev: meta.dev(),
            ino: meta.ino(),
            len: meta.len(),
            mtime: meta.mtime(),
            mtime_nsec: meta.mtime_nsec(),
        }
    }
}

type PmTilesReader = AsyncPmTilesReader<FileBackend, pmtiles::MokaCache>;

/// The archive reader and the identity of the file it was opened from (F6).
pub struct OpenArchive {
    reader: Arc<PmTilesReader>,
    identity: FileIdentity,
    /// When the identity was last checked.
    checked: Instant,
}

/// Open the archive from scratch: the file, its identity from the same descriptor, and the header and root
/// directory (blocking reads run on the blocking pool).
async fn open_fresh(path: PathBuf) -> Result<OpenArchive, String> {
    let opened = tokio::task::spawn_blocking(move || -> io::Result<(FileBackend, FileIdentity)> {
        let backend = FileBackend::open(&path)?;
        let identity = backend.identity()?;
        Ok((backend, identity))
    })
    .await
    .map_err(|e| e.to_string())?;
    let (backend, identity) = opened.map_err(|e| e.to_string())?;
    let cache = pmtiles::MokaCache {
        cache: moka::future::Cache::builder().max_capacity(2048).build(),
    };
    let reader = AsyncPmTilesReader::try_from_cached_source(backend, cache)
        .await
        .map_err(|e| e.to_string())?;
    Ok(OpenArchive {
        reader: Arc::new(reader),
        identity,
        checked: Instant::now(),
    })
}

/// The basemap archive reader. Opened on first use. Its file identity is checked at most every
/// `BASEMAP_PMTILES_RECHECK_S` seconds. A replaced or rewritten archive is reopened at that check, so a rename
/// over the file is picked up without a restart (F6). A failed reopen keeps the reader that is already open.
async fn open_archive(state: &AppState) -> Option<Arc<PmTilesReader>> {
    let recheck = Duration::from_secs(state.config.pmtiles_recheck_s);
    let proxying = !state.config.basemap_tiles_upstream.is_empty();
    {
        let read_guard = state.pmtiles.read().await;
        if let Some(open) = read_guard.as_ref()
            && open.checked.elapsed() < recheck
        {
            return Some(open.reader.clone());
        }
        if read_guard.is_none() && proxying {
            let missing = *state
                .pmtiles_missing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if missing.is_some_and(|at| at.elapsed() < recheck) {
                return None;
            }
        }
    }
    let mut slot = state.pmtiles.write().await;
    let path = state.config.pmtiles_path.clone();
    if slot.is_none() && proxying {
        let missing = *state
            .pmtiles_missing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if missing.is_some_and(|at| at.elapsed() < recheck) {
            return None;
        }
    }
    if let Some(open) = slot.as_mut() {
        if open.checked.elapsed() < recheck {
            return Some(open.reader.clone());
        }
        let probe = path.clone();
        let now = tokio::task::spawn_blocking(move || {
            std::fs::metadata(probe).ok().map(|m| FileIdentity::of(&m))
        })
        .await
        .ok()
        .flatten();
        if now.as_ref() == Some(&open.identity) {
            open.checked = Instant::now();
            return Some(open.reader.clone());
        }
        tracing::info!(path = %path.display(), "basemap archive changed on disk; reopening");
    }
    match open_fresh(path.clone()).await {
        Ok(fresh) => {
            let reader = fresh.reader.clone();
            *slot = Some(fresh);
            *state
                .pmtiles_missing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            Some(reader)
        }
        Err(_) if slot.is_none() && proxying && !path.exists() => {
            // No archive file with an upstream to proxy to is a normal setup, not an error. Say so once, then
            // look again only after the recheck interval, so a file that appears later is still picked up.
            let mut missing = state
                .pmtiles_missing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if missing.is_none() {
                tracing::warn!(path = %path.display(), "basemap archive file not found; proxying /basemap/tiles to the upstream");
            }
            *missing = Some(Instant::now());
            None
        }
        Err(err) => {
            tracing::error!(path = %path.display(), "basemap archive unavailable: {err}");
            // Keep serving the reader that is open. Its file descriptor still reads the old bytes.
            slot.as_mut().map(|open| {
                open.checked = Instant::now();
                open.reader.clone()
            })
        }
    }
}

/// `GET /basemap/tiles/{z}/{x}/{y}.mvt`: 200 with the stored bytes, 204 for a missing tile.
pub async fn get_vector_tile(
    State(state): State<AppState>,
    Path((z, x, ymvt)): Path<(String, String, String)>,
) -> Response {
    let Some(y) = ymvt.strip_suffix(".mvt") else {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    };
    let (Ok(zoom), Ok(xn), Ok(yn)) = (z.parse::<u8>(), x.parse::<u32>(), y.parse::<u32>()) else {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    };
    let Ok(coord) = TileCoord::new(zoom, xn, yn) else {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    };
    let Some(reader) = open_archive(&state).await else {
        if !state.config.basemap_tiles_upstream.is_empty() {
            return proxy_vector_tile(&state, zoom, xn, yn).await;
        }
        return respond::caddy_error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let encoding = reader.get_header().tile_compression.content_encoding();
    match crate::traces::dependency("PMTiles read", reader.get_tile(coord), Result::is_err).await {
        Ok(Some(data)) => {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/x-protobuf"),
            );
            if let Some(enc) = encoding {
                headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static(enc));
            }
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=86400"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            );
            (StatusCode::OK, headers, data).into_response()
        }
        Ok(None) => {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=86400"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            );
            (StatusCode::NO_CONTENT, headers).into_response()
        }
        Err(err) => {
            tracing::error!("basemap tile read failed: {err}");
            respond::caddy_error(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Proxy one vector tile to the go-pmtiles server, as Caddy did:
/// `/basemap/tiles/{z}/{x}/{y}.mvt` becomes `{upstream}/basemap/{z}/{x}/{y}.mvt` (archive `basemap`).
/// Status, body and the content headers pass through; cache and CORS headers are set like Caddy's.
async fn proxy_vector_tile(state: &AppState, z: u8, x: u32, y: u32) -> Response {
    let url = format!(
        "{}/basemap/{z}/{x}/{y}.mvt",
        state.config.basemap_tiles_upstream
    );
    // Tiles are stored gzip-encoded; pass the bytes through untouched instead of letting the shared
    // client decompress them (it advertises and decodes gzip).
    static PASSTHROUGH: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    let client = PASSTHROUGH.get_or_init(|| {
        reqwest::Client::builder()
            .no_gzip()
            .build()
            .unwrap_or_else(|_| state.http.clone())
    });
    let fetched = match upstream::get(
        "Basemap vector tile",
        client,
        &url,
        &[],
        &[],
        Duration::from_secs(15),
    )
    .await
    {
        Ok(f) => f,
        Err(err) => {
            tracing::warn!("basemap tile proxy to {url} failed: {err}");
            return respond::caddy_error(StatusCode::BAD_GATEWAY);
        }
    };
    if fetched.status.is_client_error() || fetched.status.is_server_error() {
        return respond::caddy_error(fetched.status);
    }
    let mut headers = HeaderMap::new();
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_ENCODING,
        header::ETAG,
        header::LAST_MODIFIED,
    ] {
        if let Some(v) = fetched.headers.get(&name) {
            headers.insert(name, v.clone());
        }
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    (fetched.status, headers, fetched.body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imagery_regexp_forms() {
        assert_eq!(
            imagery_parts("0", "1", "2.jpg"),
            Some((0, "1".into(), "2".into()))
        );
        assert_eq!(imagery_parts("16", "65535", "7.jpg").map(|p| p.0), Some(16));
        assert_eq!(imagery_parts("17", "1", "2.jpg"), None);
        assert_eq!(imagery_parts("01", "1", "2.jpg"), None);
        assert_eq!(imagery_parts("3", "x", "2.jpg"), None);
        assert_eq!(imagery_parts("3", "1", "2.png"), None);
    }

    #[tokio::test]
    async fn file_backend_clamps_reads_to_the_snapshot_length() {
        use pmtiles::AsyncBackend;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("a.bin");
        std::fs::write(&path, b"0123456789").expect("write");
        let backend = FileBackend::open(&path).expect("open");
        assert_eq!(
            backend.read(0, 4).await.expect("read").bytes.as_ref(),
            b"0123"
        );
        assert_eq!(
            backend
                .read(8, 10)
                .await
                .expect("short read")
                .bytes
                .as_ref(),
            b"89"
        );
        assert!(backend.read(10, 1).await.expect("at end").bytes.is_empty());
        assert!(
            backend.read(11, 1).await.is_err(),
            "past the end is an error, as with mmap"
        );
        // Growth after open is not visible: the snapshot length bounds every read.
        std::fs::write(&path, b"0123456789abcdef").expect("grow");
        assert_eq!(backend.read(10, 6).await.expect("read").bytes.len(), 0);
    }

    #[test]
    fn vector_layers_match_geometry_type() {
        // Protomaps mixes lines and points into polygon layers; a fill closes each line into a wedge (#350).
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/basemap/styles");
        let has = |l: &serde_json::Value, geom: &str| {
            l["filter"]
                .to_string()
                .contains(&format!(r#"["==","$type","{geom}"]"#))
        };
        for name in ["positron.json", "dark-matter.json"] {
            let style: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(dir.join(name)).expect("read"))
                    .expect("json");
            let layers = style["layers"].as_array().expect("layers");
            for l in layers.iter().filter(|l| l["type"] == "fill") {
                assert!(
                    has(l, "Polygon"),
                    "{name}: fill {} needs a Polygon filter",
                    l["id"]
                );
            }
            for l in layers
                .iter()
                .filter(|l| l["type"] == "line" && l["source-layer"] == "water")
            {
                assert!(
                    has(l, "LineString"),
                    "{name}: line {} needs a LineString filter",
                    l["id"]
                );
            }
            let ids: Vec<_> = layers.iter().filter_map(|l| l["id"].as_str()).collect();
            assert!(ids.contains(&"water_river"), "{name}: river lines missing");
        }
    }

    #[test]
    fn upstream_cache_headers_are_dropped() {
        let mut up = HeaderMap::new();
        up.insert(header::CACHE_CONTROL, HeaderValue::from_static("max-age=5"));
        up.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
        let mut out = HeaderMap::new();
        copy_upstream_headers(&up, &mut out);
        assert!(out.get(header::CACHE_CONTROL).is_none());
        assert_eq!(out[header::CONTENT_TYPE], "image/jpeg");
    }

    #[test]
    fn packed_meta_parses_rts1_and_legacy() {
        let rts = parse_packed_meta(br#"{"v":2,"slots":["a","b"],"format":"rts1"}"#).unwrap();
        assert_eq!(
            rts,
            PackedMetaEntry::Rts1 {
                v: 2,
                gens: vec![2, 2]
            }
        );
        let gens = parse_packed_meta(br#"{"v":3,"slots":["a","b"],"gens":[1,3],"format":"rts1"}"#);
        assert_eq!(
            gens.unwrap(),
            PackedMetaEntry::Rts1 {
                v: 3,
                gens: vec![1, 3]
            }
        );
        let legacy = parse_packed_meta(br#"{"v":1,"slots":["a"]}"#).unwrap();
        assert!(matches!(legacy, PackedMetaEntry::Legacy));
        assert!(parse_packed_meta(br#"{"format":"rts1"}"#).is_err());
    }

    #[test]
    fn encode_packed_rgb8_and_slot_assemble_roundtrip() {
        let tile_size = 4usize;
        let plane0 = vec![15u8; tile_size * tile_size];
        let plane1 = vec![77u8; tile_size * tile_size];
        let b0 = radar_core::tile_bundle::SlotBundle::parse_vec(
            radar_core::tile_bundle::SlotBundle::encode(tile_size as u32, &[(4, 1, 2, &plane0)])
                .unwrap(),
        )
        .unwrap();
        let b1 = radar_core::tile_bundle::SlotBundle::parse_vec(
            radar_core::tile_bundle::SlotBundle::encode(tile_size as u32, &[(4, 1, 2, &plane1)])
                .unwrap(),
        )
        .unwrap();

        let (w, h) = radar_core::tile_bundle::packed_atlas_dims(2, tile_size);
        let mut atlas = vec![0u8; w * h * 3];
        for (slot, sb) in [&b0, &b1].into_iter().enumerate() {
            if let Some(plane) = sb.get_plane(4, 1, 2).unwrap() {
                let (x0, y0, ch) = radar_core::tile_bundle::packed_slot_position(slot, tile_size);
                radar_core::tile_bundle::write_packed_plane(
                    &mut atlas, w, x0, y0, ch, tile_size, &plane,
                );
            }
        }
        let encoded = encode_packed_rgb8(&atlas, w, h).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(&encoded));
        let mut reader = decoder.read_info().unwrap();
        let mut decoded = vec![0u8; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut decoded).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!(info.width as usize, w);
        assert_eq!(info.height as usize, h);
        assert_eq!(decoded[0], 15);
        assert_eq!(decoded[1], 77);
        assert_eq!(decoded[2], 0);
    }

    /// Path-style mock S3 serving GETs from `objects`; counts requests per key.
    async fn mock_s3(
        objects: Arc<std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>>,
    ) -> &'static radar_core::object_store::S3Store {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let objects = Arc::clone(&objects);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16384];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let target = head.split_whitespace().nth(1).unwrap_or_default();
                    let key =
                        percent_encoding::percent_decode_str(target.trim_start_matches("/radar/"))
                            .decode_utf8_lossy()
                            .into_owned();
                    let body = objects.lock().unwrap().get(&key).cloned();
                    let (status, body) = match body {
                        Some(b) => ("200 OK", b),
                        None => ("404 Not Found", Vec::new()),
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(&body).await;
                });
            }
        });
        Box::leak(Box::new(
            radar_core::object_store::S3Store::new(radar_core::object_store::S3Config {
                endpoint: format!("http://{addr}"),
                bucket: "radar".into(),
                access_key_id: "ak".into(),
                secret_access_key: "sk".into(),
                region: "us-east-1".into(),
                prefix: String::new(),
                read_grids_s3: true,
                read_tiles_s3: true,
                grid_dir: PathBuf::from("/data/grids"),
                tile_dir: PathBuf::from("/data/tiles"),
            })
            .unwrap(),
        ))
    }

    type Objects = Arc<std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>>;

    const BUCKET: &str = "packed/radar/b1";

    fn publish(objects: &Objects, v: u64, codes: &[u8]) {
        let tile = 4usize;
        let mut map = objects.lock().unwrap();
        for (slot, &code) in codes.iter().enumerate() {
            let plane = vec![code; tile * tile];
            let rts =
                radar_core::tile_bundle::SlotBundle::encode(tile as u32, &[(3, 1, 2, &plane)])
                    .unwrap();
            map.insert(
                radar_core::object_store::packed_slot_key_for_rel(BUCKET, slot),
                rts,
            );
        }
        let slots: Vec<String> = (0..codes.len()).map(|i| format!("t{i}")).collect();
        let meta = serde_json::json!({"v": v, "slots": slots, "format": "rts1"});
        map.insert(
            radar_core::object_store::packed_bucket_meta_key_for_rel(BUCKET),
            serde_json::to_vec(&meta).unwrap(),
        );
    }

    async fn body_of(resp: Response) -> (StatusCode, String, Vec<u8>) {
        let status = resp.status();
        let cc = resp
            .headers()
            .get(header::CACHE_CONTROL)
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        (status, cc, body)
    }

    #[tokio::test]
    async fn same_slot_rewrite_is_not_served_stale_by_a_warm_replica() {
        let objects: Objects = Arc::default();
        let s3 = mock_s3(Arc::clone(&objects)).await;
        let warm = S3TileCache::with_budget(64 * 1024 * 1024);
        let rel = format!("/{BUCKET}/3/1/2.png");
        publish(&objects, 1, &[10]);
        let (status, _, v1) = body_of(warm.serve(s3, &rel, Some("v=1")).await).await;
        assert_eq!(status, StatusCode::OK);

        publish(&objects, 2, &[20]);
        let (_, cc, warm_v2) = body_of(warm.serve(s3, &rel, Some("v=2")).await).await;
        let cold = S3TileCache::with_budget(64 * 1024 * 1024);
        let (_, _, cold_v2) = body_of(cold.serve(s3, &rel, Some("v=2")).await).await;
        assert_ne!(
            v1, warm_v2,
            "the rewritten slot must not come from the v1 cache"
        );
        assert_eq!(warm_v2, cold_v2, "warm and cold replicas agree");
        assert_eq!(cc, TILE_CC);
    }

    #[tokio::test]
    async fn a_miss_before_publication_is_not_cached_for_the_versioned_url() {
        let objects: Objects = Arc::default();
        let s3 = mock_s3(Arc::clone(&objects)).await;
        let cache =
            S3TileCache::with_budget_and_miss_ttl(64 * 1024 * 1024, Duration::from_millis(200));
        let rel = format!("/{BUCKET}/3/1/2.png");
        let (status, _, _) = body_of(cache.serve(s3, &rel, Some("v=1")).await).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        publish(&objects, 1, &[10]);
        tokio::time::sleep(Duration::from_millis(400)).await;
        let (status, _, body) = body_of(cache.serve(s3, &rel, Some("v=1")).await).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!body.is_empty());
    }

    #[tokio::test]
    async fn unversioned_packed_tiles_get_short_http_freshness() {
        let objects: Objects = Arc::default();
        let s3 = mock_s3(Arc::clone(&objects)).await;
        let cache = S3TileCache::with_budget(64 * 1024 * 1024);
        publish(&objects, 1, &[10]);
        let (status, cc, _) =
            body_of(cache.serve(s3, &format!("/{BUCKET}/3/1/2.png"), None).await).await;
        assert_eq!((status, cc.as_str()), (StatusCode::OK, LIVE_PACKED_CC));
        let (status, cc, _) =
            body_of(cache.serve(s3, &format!("/{BUCKET}/3/0/0.png"), None).await).await;
        assert_eq!(
            (status, cc.as_str()),
            (StatusCode::NO_CONTENT, LIVE_PACKED_CC)
        );
        let (status, cc, _) = body_of(
            cache
                .serve(s3, &format!("/{BUCKET}/3/0/0.png"), Some("v=1"))
                .await,
        )
        .await;
        assert_eq!((status, cc.as_str()), (StatusCode::NO_CONTENT, TILE_CC));
    }

    #[test]
    fn cache_budget_shares_add_up_to_the_configured_total() {
        assert_eq!(
            BUDGET_RTB_PCT
                + BUDGET_RTB_LIVE_PCT
                + BUDGET_SLOTS_PCT
                + BUDGET_ASSEMBLED_PCT
                + BUDGET_ASSEMBLED_LIVE_PCT,
            100
        );
        let cache = S3TileCache::with_budget(256 * 1024 * 1024);
        let total = cache.immutable.policy().max_capacity().unwrap()
            + cache.packed_live.policy().max_capacity().unwrap()
            + cache.slot_bundles.policy().max_capacity().unwrap()
            + cache.assembled_imm.policy().max_capacity().unwrap()
            + cache.assembled_live.policy().max_capacity().unwrap();
        assert!(total <= 256 * 1024 * 1024, "{total}");
    }
}
