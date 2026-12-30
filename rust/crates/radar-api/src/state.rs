//! Shared application state: configuration, caches, the rate limiter, metrics, the upstream HTTP
//! client, the breaker and the lazily connected Temporal client.
//!
//! Every cache is in-process and per replica (spec 11). TTL caches use `moka` with a
//! cache-wide time-to-live (entries expire `ttl` after insertion, and a hit does not extend it,
//! as the original `(insert_time, body)` tuples did). Response caches hold the encoded body and
//! are bounded by bytes. Caches filled from an upstream are `moka::future` caches, so concurrent
//! misses for one key make one upstream call. The manifest snapshot and the wind "latest" stamp are
//! single-entry caches that load once per miss. The skill snapshot is a single entry behind a
//! `Mutex`, and no lock is ever held across an `.await`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use bytes::Bytes;
use moka::future::Cache as AsyncCache;
use moka::sync::Cache;
use radar_core::nowcast_skill::SkillConfig;
use radar_core::push_tokens::PushTokenStore;
use radar_storms::StormConfig;
use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, RwLock as AsyncRwLock, Semaphore, watch};

use crate::alerts::{AlertFeed, PointZones, ZONES_TTL};
use crate::client_ip::TrustedProxies;
use crate::config::Config;
use crate::metrics::Metrics;
use crate::ratelimit::RateLimiter;

/// A parsed manifest plus its exact encoded bytes and ETag (spec 5.1).
#[derive(Debug)]
pub struct ManifestSnapshot {
    /// The normalized manifest as JSON (what the readers walk).
    pub value: Arc<Value>,
    /// Starlette-compact bytes served on 200.
    pub encoded: Bytes,
    /// `"<blake2b-96 hex>"` over `encoded`.
    pub etag: String,
}

/// The LLM breaker (spec 7.3): stop calling after N consecutive failures for a cooldown.
#[derive(Debug)]
pub struct Breaker {
    failures: u32,
    open_until: Option<Instant>,
    threshold: u32,
    cooldown: Duration,
}

impl Breaker {
    /// A closed breaker.
    #[must_use]
    pub fn new(threshold: u32, cooldown: Duration) -> Self {
        Self {
            failures: 0,
            open_until: None,
            threshold,
            cooldown,
        }
    }

    /// True when a call may be made now. There is no half-open probe.
    #[must_use]
    pub fn allow(&self, now: Instant) -> bool {
        self.open_until.is_none_or(|t| now >= t)
    }

    /// Record one outcome. Success resets the count. The threshold-th failure opens the breaker and
    /// resets the count to zero.
    pub fn record(&mut self, ok: bool, now: Instant) {
        if ok {
            self.failures = 0;
            return;
        }
        self.failures += 1;
        if self.failures >= self.threshold {
            self.open_until = Some(now + self.cooldown);
            self.failures = 0;
        }
    }
}

/// Everything the handlers share. Cloning is cheap (an `Arc`).
#[derive(Clone)]
pub struct AppState(Arc<Inner>);

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

/// The state behind [`AppState`]. Fields are public within the crate.
pub struct Inner {
    /// Process configuration.
    pub config: Config,
    /// The web radar lane, when `WEB_ROOT` is set.
    pub web: Option<crate::web::WebLane>,
    /// Shared outbound HTTP client (Open-Meteo, NWS, geocoder, Photon, LLM, USGS).
    pub http: reqwest::Client,
    /// Trusted proxies for `X-Forwarded-For`.
    pub trusted: TrustedProxies,
    /// Per-client token bucket.
    pub limiter: Mutex<RateLimiter>,
    /// Counters and the HTTP histogram.
    pub metrics: Metrics,
    /// Storm detection and prefetch settings.
    pub storm_cfg: StormConfig,
    /// Nowcast skill-log settings.
    pub skill_cfg: SkillConfig,
    /// Shared tile reader/cache used by `/tiles/*` and RainViewer compatibility routes.
    pub(crate) tiles: crate::basemap::TileFetcher,
    /// Single-entry manifest snapshot (TTL `MANIFEST_TTL`). Concurrent misses share one read.
    pub manifest: AsyncCache<(), Arc<ManifestSnapshot>>,
    /// Last successfully read manifest, served when a read fails.
    pub manifest_last_good: Mutex<Option<Arc<Value>>>,
    /// Whether a replay revision is publicly ready, checked at most every 10 s per revision.
    pub replay_ready: Cache<(String, String), bool>,
    /// Single-entry skill summary, re-read only when the skill log changes.
    pub skill: Mutex<Option<crate::nowcast::SkillCache>>,
    /// Open-Meteo bodies by rounded cell.
    pub forecast_cache: AsyncCache<String, Bytes>,
    /// Open-Meteo Marine wave bodies by rounded cell (TTL 30 min).
    pub marine_cache: AsyncCache<String, Bytes>,
    /// NOAA CO-OPS tide prediction station catalog (TTL 24 h).
    pub tide_stations_cache: AsyncCache<(), Arc<Vec<crate::tides::TideStation>>>,
    /// Pre-encoded GeoJSON FeatureCollection for `/api/tides/stations` (TTL 24 h).
    pub tide_stations_geojson: AsyncCache<(), Bytes>,
    /// Validated worker state files (`/api/lightning`, `/api/storms`, `/api/tropical`).
    pub worker_files: Cache<&'static str, (Instant, Bytes)>,
    /// Cached opened 1991-2020 normals handle once built (never negative-cached).
    pub normals_store: Mutex<Option<Arc<radar_aux::static_data::normals::Normals>>>,
    /// Short-TTL cache of parsed grid metadata files for S3 point/nowcast sampling.
    pub grid_meta_cache: Cache<PathBuf, Arc<radar_core::grid_read::GridMeta>>,
    /// NOAA CO-OPS tide predictions by `station:YYYYMMDD` (TTL 60 min).
    pub tides_cache: AsyncCache<String, Bytes>,
    /// GeoJSON 4 hPa MSLP isobar contours (TTL 30 min).
    pub isobars_cache: AsyncCache<(), Bytes>,
    /// Multi-altitude wind & temperature soundings by rounded cell (TTL 30 min).
    pub altitude_cache: AsyncCache<String, Bytes>,
    /// `/api/snow` bodies by rounded cell (TTL 15 min, byte-capped).
    pub snow_cache: AsyncCache<String, Bytes>,
    /// Wind-field responses by resolved timestamp (TTL 300 s).
    pub wind_cache: Cache<String, Bytes>,
    /// The newest timestamp present in both wind grids, one entry (TTL `MANIFEST_TTL`).
    pub wind_latest: Cache<(), String>,
    /// Nowcast point bodies (without `skill`) by `(run_id, lat3, lon3)`. No TTL.
    pub nowcast_cache: AsyncCache<(String, String, String), Bytes>,
    /// The national NWS alert feed, one entry (TTL `ALERTS_TTL_S`).
    pub alert_feed: AsyncCache<(), Arc<AlertFeed>>,
    /// NWS zones by 3-dp point key (TTL one day).
    pub alert_zones: AsyncCache<String, Arc<PointZones>>,
    /// Direct `?point=` alert bodies by 3-dp point key, for points without zones.
    pub alerts_cache: AsyncCache<String, (Bytes, std::time::Instant)>,
    /// Encoded SPC outlook responses by day (1..=3).
    pub outlook_cache: AsyncCache<i64, Bytes>,
    /// Last-good SPC products; each lock coalesces refreshes for one product kind.
    pub spc_products: [AsyncMutex<crate::spc::Snapshot>; 2],
    /// Geocoder search results by `query|limit`.
    pub geocode_cache: AsyncCache<String, Bytes>,
    /// Reverse-geocode results by 3-dp point.
    pub reverse_cache: AsyncCache<String, Bytes>,
    /// Briefing and explainer bodies (TTL `BRIEFING_TTL_S`, max 512).
    pub briefing_cache: Cache<String, Arc<Value>>,
    /// The LLM breaker.
    pub breaker: Mutex<Breaker>,
    /// LLM concurrency guard. Acquisition is non-blocking, so callers never queue.
    pub llm_slots: Semaphore,
    /// Single-flight map for briefings: followers wait on the leader's watch channel.
    pub inflight: Mutex<HashMap<String, watch::Receiver<Option<Arc<Value>>>>>,
    /// Persistent + RAM USGS imagery cache with stale-on-error and per-key coalescing (#375).
    pub imagery_cache: crate::imagery_cache::ImageryStore,
    /// Satellite tiles by `(epoch minute, z, x, y)`, weighted by body length. `try_get_with` makes
    /// concurrent misses for one tile share one GIBS fetch.
    pub satellite_tiles: moka::future::Cache<crate::satellite::TileKey, Bytes>,
    /// Historical radar archive tiles by `(epoch minute, z, x, y)`, weighted by body length.
    pub archive_radar_tiles: moka::future::Cache<crate::archive::ArchiveTileKey, Bytes>,
    /// GIBS frame times for the `satellite` manifest layer.
    pub satellite_domain: crate::satellite::DomainCache,
    /// Cached `radar-na` and `precip-sat` PNG tiles, weighted by body length.
    pub radar_na_tiles: moka::future::Cache<crate::north_america_radar::TileKey, Bytes>,
    /// ECCC GeoMet frame times for `radar-na`.
    pub radar_na_domain: crate::north_america_radar::DomainCache,
    /// NASA GIBS IMERG frame times for `precip-sat`.
    pub precip_sat_domain: crate::north_america_radar::DomainCache,
    /// Lazily connected Temporal client. Reset to `None` after an RPC failure.
    pub temporal: AsyncMutex<Option<temporalio_client::Client>>,
    /// The basemap archive, opened on first use and reopened when the file is replaced (F6).
    pub pmtiles: AsyncRwLock<Option<crate::basemap::OpenArchive>>,
    /// When the archive file was last found missing while an upstream is set. Requests proxy without
    /// retrying `open` until the recheck interval passes. `None` once the archive opens.
    pub pmtiles_missing: Mutex<Option<Instant>>,
    /// SQLite push-token store under `STATE_DIR`.
    pub push_tokens: PushTokenStore,
    /// The Level II viewport service. Unset (all its routes 404) unless the gate is on.
    pub level2: std::sync::OnceLock<Arc<radar_level2::service::Level2Service>>,
    /// Per-client bucket for `POST /api/level2/views` on top of the global limiter.
    pub level2_limiter: Mutex<RateLimiter>,
    /// Per-client bucket for `/api/telemetry/v1/*` on top of the global limiter.
    pub telemetry_limiter: Mutex<RateLimiter>,
    /// Telemetry relays in flight; acquisition is non-blocking.
    pub telemetry_slots: Semaphore,
    /// Client for the telemetry relay: no redirects, so it only ever reaches `OTLP_UPSTREAM`.
    pub telemetry_http: reqwest::Client,
    pub(crate) traces: Option<radar_core::traces::Exporter>,
    pub(crate) trace_limiter: Mutex<RateLimiter>,
}

/// A moka weight in bytes, saturating at `u32::MAX`.
#[must_use]
pub fn weight(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
}

impl AppState {
    /// State from the process environment (`Config::from_env`).
    ///
    /// # Errors
    /// Fails on an invalid environment value or an invalid `TRUSTED_PROXIES` entry.
    pub fn from_env() -> Result<Self> {
        Self::new(Config::from_env()?)
    }

    /// State from an explicit configuration. Does not touch the network: the Temporal connection
    /// is made on the first `/v1` request that needs it.
    ///
    /// # Errors
    /// Fails on an invalid `TRUSTED_PROXIES` entry, a bad storm or skill setting, or an HTTP client
    /// build error.
    pub fn new(config: Config) -> Result<Self> {
        let trusted = TrustedProxies::with_extra(&config.trusted_proxies_extra)
            .map_err(|e| anyhow::anyhow!("TRUSTED_PROXIES: {e}"))?;
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(20)
            .build()
            .context("building the upstream HTTP client")?;
        let telemetry_http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("building the telemetry HTTP client")?;
        let storm_cfg = StormConfig::from_env().context("storm configuration")?;
        let skill_cfg = SkillConfig::from_env().context("nowcast skill configuration")?;
        let ttl = |secs: u64| Duration::from_secs(secs);
        let imagery_cache = crate::imagery_cache::ImageryStore::open(
            crate::imagery_cache::ImageryPolicy {
                dir: config.imagery_cache_dir.clone(),
                disk_max_bytes: config.imagery_disk_max_bytes,
                fresh_s: config.imagery_fresh_s,
                not_found_ttl_s: config.imagery_not_found_ttl_s,
                inactive_s: config.imagery_inactive_s,
            },
            config.imagery_cache_max_bytes,
        )
        .context("opening imagery cache")?;
        let satellite_tiles = moka::future::Cache::builder()
            .max_capacity(config.satellite_cache_max_bytes)
            .weigher(|_k: &crate::satellite::TileKey, v: &Bytes| {
                u32::try_from(v.len()).unwrap_or(u32::MAX)
            })
            .time_to_live(Duration::from_secs(
                crate::satellite::ACCEPT_WINDOW_S.unsigned_abs(),
            ))
            .build();
        let archive_radar_tiles = moka::future::Cache::builder()
            .max_capacity(config.satellite_cache_max_bytes)
            .weigher(|_k: &crate::archive::ArchiveTileKey, v: &Bytes| {
                u32::try_from(v.len()).unwrap_or(u32::MAX)
            })
            .time_to_live(Duration::from_secs(86_400))
            .build();
        let radar_na_tiles = moka::future::Cache::builder()
            .max_capacity(config.radar_na_cache_max_bytes)
            .weigher(|_k: &crate::north_america_radar::TileKey, v: &Bytes| {
                u32::try_from(v.len()).unwrap_or(u32::MAX)
            })
            .time_to_live(Duration::from_secs(6 * 3600))
            .build();
        let web = crate::web::WebLane::from_config(&config)?;
        let tiles = crate::basemap::TileFetcher::new(config.tile_dir.clone());
        let inner = Inner {
            web,
            tiles,
            limiter: Mutex::new(RateLimiter::new(
                config.rate_limit_rps,
                config.rate_limit_burst,
            )),
            trusted,
            http,
            metrics: Metrics::default(),
            storm_cfg,
            skill_cfg,
            manifest: AsyncCache::builder()
                .max_capacity(1)
                .time_to_live(crate::manifest::MANIFEST_TTL)
                .build(),
            manifest_last_good: Mutex::new(None),
            replay_ready: Cache::builder()
                .max_capacity(256)
                .time_to_live(Duration::from_secs(10))
                .build(),
            skill: Mutex::new(None),
            forecast_cache: AsyncCache::builder()
                .max_capacity(config.forecast_cache_max_bytes)
                .weigher(|k: &String, v: &Bytes| weight(k.len() + v.len()))
                .time_to_live(ttl(config.forecast_ttl_s))
                .build(),
            marine_cache: AsyncCache::builder()
                .max_capacity(16 << 20)
                .weigher(|k: &String, v: &Bytes| weight(k.len() + v.len()))
                .time_to_live(ttl(crate::marine::TTL_S))
                .build(),
            tide_stations_cache: AsyncCache::builder()
                .max_capacity(1)
                .time_to_live(ttl(crate::tides::STATIONS_TTL_S))
                .build(),
            tide_stations_geojson: AsyncCache::builder()
                .max_capacity(1)
                .time_to_live(ttl(crate::tides::STATIONS_TTL_S))
                .build(),
            worker_files: Cache::builder().max_capacity(8).build(),
            normals_store: Mutex::new(None),
            grid_meta_cache: Cache::builder()
                .max_capacity(512)
                .time_to_live(ttl(30))
                .build(),
            tides_cache: AsyncCache::builder()
                .max_capacity(16 << 20)
                .weigher(|k: &String, v: &Bytes| weight(k.len() + v.len()))
                .time_to_live(ttl(crate::tides::TIDES_TTL_S))
                .build(),
            isobars_cache: AsyncCache::builder()
                .max_capacity(1)
                .time_to_live(ttl(crate::isobars::TTL_S))
                .build(),
            altitude_cache: AsyncCache::builder()
                .max_capacity(8 << 20)
                .weigher(|k: &String, v: &Bytes| weight(k.len() + v.len()))
                .time_to_live(ttl(crate::isobars::TTL_S))
                .build(),
            snow_cache: AsyncCache::builder()
                .max_capacity(config.snow_cache_max_bytes)
                .weigher(|k: &String, v: &Bytes| weight(k.len() + v.len()))
                .time_to_live(ttl(crate::snow::TTL_S))
                .build(),
            wind_cache: Cache::builder()
                .max_capacity(config.wind_cache_max_bytes)
                .weigher(|k: &String, v: &Bytes| weight(k.len() + v.len()))
                .time_to_live(ttl(300))
                .build(),
            wind_latest: Cache::builder()
                .max_capacity(1)
                .time_to_live(crate::manifest::MANIFEST_TTL)
                .build(),
            nowcast_cache: AsyncCache::builder()
                .max_capacity(config.nowcast_point_cache_max_bytes)
                .weigher(|k: &(String, String, String), v: &Bytes| {
                    weight(k.0.len() + k.1.len() + k.2.len() + v.len())
                })
                .build(),
            alert_feed: AsyncCache::builder()
                .max_capacity(1)
                .time_to_live(ttl(config.alerts_ttl_s))
                .build(),
            alert_zones: AsyncCache::builder()
                .max_capacity(config.alerts_cache_max_bytes)
                .weigher(|k: &String, v: &Arc<PointZones>| weight(k.len() + v.weight()))
                .time_to_live(ZONES_TTL)
                .build(),
            alerts_cache: AsyncCache::builder()
                .max_capacity(config.alerts_cache_max_bytes)
                .weigher(|k: &String, v: &(Bytes, std::time::Instant)| weight(k.len() + v.0.len()))
                .time_to_live(ttl(config.alerts_ttl_s))
                .build(),
            spc_products: std::array::from_fn(|_| AsyncMutex::new(crate::spc::Snapshot::default())),
            outlook_cache: AsyncCache::builder()
                .max_capacity(3)
                .time_to_live(ttl(crate::outlooks::OUTLOOK_TTL_S))
                .build(),
            geocode_cache: AsyncCache::builder()
                .max_capacity(config.geocode_cache_max_bytes)
                .weigher(|k: &String, v: &Bytes| weight(k.len() + v.len()))
                .time_to_live(ttl(config.geocode_ttl_s))
                .build(),
            reverse_cache: AsyncCache::builder()
                .max_capacity(config.geocode_cache_max_bytes)
                .weigher(|k: &String, v: &Bytes| weight(k.len() + v.len()))
                .time_to_live(ttl(config.geocode_ttl_s))
                .build(),
            briefing_cache: Cache::builder()
                .max_capacity(512)
                .time_to_live(ttl(config.briefing_ttl_s))
                .build(),
            breaker: Mutex::new(Breaker::new(
                config.llm_breaker_failures,
                Duration::from_secs(config.llm_breaker_cooldown_s),
            )),
            llm_slots: Semaphore::new(config.llm_max_concurrency.max(1)),
            inflight: Mutex::new(HashMap::new()),
            imagery_cache,
            satellite_tiles,
            archive_radar_tiles,
            satellite_domain: crate::satellite::DomainCache::default(),
            radar_na_tiles,
            radar_na_domain: crate::north_america_radar::DomainCache::default(),
            precip_sat_domain: crate::north_america_radar::DomainCache::default(),
            temporal: AsyncMutex::new(None),
            pmtiles: AsyncRwLock::new(None),
            pmtiles_missing: Mutex::new(None),
            push_tokens: PushTokenStore::new(config.state_dir.clone()),
            level2: std::sync::OnceLock::new(),
            level2_limiter: Mutex::new(RateLimiter::new(0.5, 10.0)),
            telemetry_limiter: Mutex::new(RateLimiter::new(
                config.telemetry_rate_per_min / 60.0,
                config.telemetry_rate_burst,
            )),
            telemetry_slots: Semaphore::new(crate::telemetry::MAX_IN_FLIGHT),
            // Separate process-wide budgets for client reports and server spans, including static tiles.
            trace_limiter: Mutex::new(RateLimiter::new(
                config.rate_limit_rps,
                config.rate_limit_burst,
            )),
            traces: radar_core::traces::exporter(&config.otlp_upstream, &telemetry_http),
            telemetry_http,
            config,
        };
        Ok(Self(Arc::new(inner)))
    }

    /// Attaches the Level II viewport service once; a second call is ignored.
    pub fn set_level2(&self, service: radar_level2::service::Level2Service) {
        let _ = self.level2.set(Arc::new(service));
    }

    /// Path of the nowcast status file (`STATE_DIR/nowcast-status.json`).
    #[must_use]
    pub fn state_file(&self, name: &str) -> PathBuf {
        self.config.state_dir.join(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn response_caches_are_bounded_by_bytes_not_entries() {
        let dir = std::env::temp_dir();
        let mut config = Config::defaults_for(dir.clone(), dir.clone(), dir);
        config.geocode_cache_max_bytes = 10_000;
        let state = AppState::new(config).expect("state");
        for i in 0..40 {
            state
                .geocode_cache
                .insert(format!("q{i}"), Bytes::from(vec![b'x'; 1000]))
                .await;
        }
        state.geocode_cache.run_pending_tasks().await;
        assert!(state.geocode_cache.weighted_size() <= 10_000);
        assert!(state.geocode_cache.entry_count() < 10);
        // One body larger than the whole budget is not kept.
        state
            .geocode_cache
            .insert("big".into(), Bytes::from(vec![b'x'; 20_000]))
            .await;
        state.geocode_cache.run_pending_tasks().await;
        assert!(state.geocode_cache.get("big").await.is_none());
    }

    #[test]
    fn breaker_opens_at_threshold_and_resets_count() {
        // Spec 15.7 #48: with threshold 3, the third consecutive failure opens the breaker.
        let t0 = Instant::now();
        let mut b = Breaker::new(3, Duration::from_secs(300));
        b.record(false, t0);
        b.record(false, t0);
        assert!(b.allow(t0));
        b.record(false, t0);
        assert!(!b.allow(t0));
        assert!(!b.allow(t0 + Duration::from_secs(299)));
        assert!(b.allow(t0 + Duration::from_secs(300)));
    }

    #[test]
    fn breaker_success_resets_failures() {
        let t0 = Instant::now();
        let mut b = Breaker::new(2, Duration::from_secs(10));
        b.record(false, t0);
        b.record(true, t0);
        b.record(false, t0);
        assert!(b.allow(t0));
    }
}
