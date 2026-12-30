//! Process configuration, read once at startup from the environment.
//!
//! Names and defaults follow `spec-api.md` section 14 (the **code** defaults, where the docs
//! disagree). The server reads them once in
//! [`Config::from_env`]. Numeric values use the strict `radar_core::env` parsers: a value that
//! does not parse is a startup error, not a silent default.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result};
use radar_core::env;

const MIB: i64 = 1024 * 1024;

/// Every setting the API reads. Fields are public so tests and the `radar` binary can override them.
#[derive(Debug, Clone)]
pub struct Config {
    /// Listen address. `LISTEN_ADDR`, default `0.0.0.0:8080` (the Caddy port this replaces).
    pub listen_addr: SocketAddr,
    /// `TILE_DIR`, served at `/tiles/*`. Default `/data/tiles`.
    pub tile_dir: PathBuf,
    /// `GRID_DIR`, read by the inspector, nowcast and wind routes. Default `/data/grids`.
    pub grid_dir: PathBuf,
    /// `STATE_DIR`, holds manifest, storms, lightning, tropical, nowcast files and push tokens.
    pub state_dir: PathBuf,
    /// `BASEMAP_ROOT`, the static root for `/basemap/styles/*` and `/basemap/fonts/*`
    /// (Caddy's `root * /srv/basemap`). Default `/srv/basemap`.
    pub basemap_root: PathBuf,
    /// `WEB_ROOT`, the built web radar (`web/dist`) served on every path no other route owns.
    /// Unset or empty turns it off. The api image sets `/srv/web`.
    pub web_root: Option<PathBuf>,
    /// `WEB_ANALYTICS_ORIGIN`: the analytics origins the web radar's CSP allows, `;`-separated
    /// (the Umami host). Default empty (none).
    pub web_analytics_origin: String,
    /// `BASEMAP_PMTILES`, the archive served at `/basemap/tiles/{z}/{x}/{y}.mvt`.
    /// Default `/data/basemap.pmtiles` (where the image copies it).
    pub pmtiles_path: PathBuf,
    /// `BASEMAP_PMTILES_RECHECK_S`. Seconds between identity checks of the archive file (F6). A replaced
    /// file is reopened at the next check after the interval. Default 10. Zero checks on every request.
    pub pmtiles_recheck_s: u64,
    /// `OPEN_METEO_BASE`. Default `https://api.open-meteo.com/v1/forecast`.
    pub open_meteo_base: String,
    /// `OPEN_METEO_MARINE_BASE`. Default `https://marine-api.open-meteo.com/v1/marine`.
    pub open_meteo_marine_base: String,
    /// `NOAA_COOPS_MDAPI_BASE`. Default `https://api.tidesandcurrents.noaa.gov/mdapi/prod/webapi`.
    pub noaa_coops_mdapi_base: String,
    /// `NOAA_COOPS_DATA_BASE`. Default `https://api.tidesandcurrents.noaa.gov/api/prod/datagetter`.
    pub noaa_coops_data_base: String,
    /// `RADAR_ARCHIVE_TILE_BASE`. Free public IEM NEXRAD composite archive tile base (up to 1 year).
    /// Default `https://mesonet.agron.iastate.edu/cache/tile.py/1.0.0`. Empty disables it.
    pub radar_archive_tile_base: String,
    /// `MRMS_MAX_AGE_S`, staleness threshold for health. Default 600.
    pub mrms_max_age_s: i64,
    /// `FORECAST_TTL_S`. Default 900 (code), not the 300 in the docs.
    pub forecast_ttl_s: u64,
    /// `FORECAST_CACHE_MAX_BYTES` (new; replaces `FORECAST_CACHE_MAX_ENTRIES`). Default 64 MiB.
    pub forecast_cache_max_bytes: u64,
    /// `WIND_CACHE_MAX_BYTES` (new; replaces `WIND_CACHE_MAX_ENTRIES`). Default 32 MiB.
    pub wind_cache_max_bytes: u64,
    /// `NOWCAST_POINT_CACHE_MAX_BYTES` (new; replaces `NOWCAST_POINT_CACHE_MAX_ENTRIES`). Default 16 MiB.
    pub nowcast_point_cache_max_bytes: u64,
    /// `SNOW_CACHE_MAX_BYTES`. Byte budget for `/api/snow` bodies (15 min TTL). Default 8 MiB.
    pub snow_cache_max_bytes: u64,
    /// `API_RATE_LIMIT_RPS`. Default 20.
    pub rate_limit_rps: f64,
    /// `API_RATE_LIMIT_BURST`. Default 60.
    pub rate_limit_burst: f64,
    /// `DISABLE_WORKFLOW_ROUTES`: only the exact value `1` disables the `/v1` routes.
    pub workflow_routes_enabled: bool,
    /// `WORKFLOW_AUTH_SIGNING_KEY`, falling back to `WORKFLOW_API_SIGNING_KEY`. Empty means unconfigured.
    pub workflow_signing_key: Vec<u8>,
    /// `TEMPORAL_ADDRESS`. Default `localhost:7233` (code).
    pub temporal_address: String,
    /// `TEMPORAL_NAMESPACE`. Default `default`.
    pub temporal_namespace: String,
    /// `TEMPORAL_ALERTS_TASK_QUEUE`. Default `radar-ng-alerts`.
    pub temporal_alerts_task_queue: String,
    /// `LLM_BASE_URL` without a trailing slash. Empty disables the LLM routes.
    pub llm_base_url: String,
    /// `LLM_API_KEY`.
    pub llm_api_key: String,
    /// `LLM_MODEL`. Default `qwen4-35b-a3b`.
    pub llm_model: String,
    /// `LLM_TIMEOUT_S`. Default 20.
    pub llm_timeout_s: f64,
    /// `LLM_MAX_CONCURRENCY`. Default 2.
    pub llm_max_concurrency: usize,
    /// `BRIEFING_TTL_S`, also the explainer cache TTL. Default 600.
    pub briefing_ttl_s: u64,
    /// `LLM_BREAKER_FAILURES`. Default 3.
    pub llm_breaker_failures: u32,
    /// `LLM_BREAKER_COOLDOWN_S`. Default 300.
    pub llm_breaker_cooldown_s: u64,
    /// `NWS_POINT_ALERTS_URL`. Default `https://api.weather.gov/alerts/active`.
    pub nws_point_alerts_url: String,
    /// `NWS_ALERT_DETAIL_BASE` (new, defect D14). Default `https://api.weather.gov/alerts`.
    pub nws_alert_detail_base: String,
    /// `NWS_USER_AGENT`. Default `(radar-ng, admin@example.com)` as in the code.
    pub nws_user_agent: String,
    /// `SPC_OUTLOOK_BASE`. Default `https://www.spc.noaa.gov/products/outlook`.
    pub spc_outlook_base: String,
    /// `SPC_PRODUCTS_BASE`. Default `https://www.spc.noaa.gov/products`.
    pub spc_products_base: String,
    /// `ALERTS_TTL_S`. Default 60.
    pub alerts_ttl_s: u64,
    /// `ALERTS_CACHE_MAX_BYTES` (new; replaces `ALERTS_CACHE_MAX_ENTRIES`). Budget for the point
    /// fallback bodies and, separately, for the point-to-zone lookups. Default 16 MiB.
    pub alerts_cache_max_bytes: u64,
    /// `NWS_POINTS_URL` (new). Default `https://api.weather.gov/points`.
    pub nws_points_url: String,
    /// `GEOCODER_URL`, wins over Photon when set.
    pub geocoder_url: String,
    /// `PHOTON_URL`.
    pub photon_url: String,
    /// `GEOCODE_TTL_S`. Default 86400.
    pub geocode_ttl_s: u64,
    /// `GEOCODE_CACHE_MAX_BYTES` (new; replaces `GEOCODE_CACHE_MAX_ENTRIES`). Default 8 MiB each for
    /// the forward and reverse caches.
    pub geocode_cache_max_bytes: u64,
    /// `PLACES_UPSTREAM_TIMEOUT_S`. Default 6.
    pub places_timeout_s: f64,
    /// `USGS_IMAGERY_BASE` (new). Default `https://basemap.nationalmap.gov`.
    pub usgs_imagery_base: String,
    /// `BASEMAP_TILES_UPSTREAM`: a go-pmtiles server to proxy `/basemap/tiles/*` to when the local
    /// `BASEMAP_PMTILES` archive is absent (Caddy's `reverse_proxy basemap:8081`). Default
    /// `http://basemap:8081`, so the image drops into a cluster that still runs the basemap service.
    /// Empty disables the fallback.
    pub basemap_tiles_upstream: String,
    /// `IMAGERY_CACHE_MAX_BYTES` (new, moka). Default 128 MiB. Zero disables the cache.
    pub imagery_cache_max_bytes: u64,
    /// `IMAGERY_CACHE_DIR`: optional persistent disk cache directory for USGS imagery (issue #375).
    /// Unset keeps RAM-only caching.
    pub imagery_cache_dir: Option<PathBuf>,
    /// `IMAGERY_DISK_MAX_BYTES`: byte budget for persistent imagery disk cache. Default 18 GiB.
    pub imagery_disk_max_bytes: u64,
    /// `IMAGERY_FRESH_S`: freshness window for cached 200 imagery tiles. Default 30 days.
    pub imagery_fresh_s: u64,
    /// `IMAGERY_NOT_FOUND_TTL_S`: negative cache TTL for upstream 404s. Default 1 day.
    pub imagery_not_found_ttl_s: u64,
    /// `IMAGERY_INACTIVE_S`: inactivity expiry for unused imagery tiles. Default 365 days.
    pub imagery_inactive_s: u64,
    /// `GIBS_WMTS_BASE`: NASA GIBS WMTS root for the satellite layer (tiles and DescribeDomains).
    /// Default `https://gibs.earthdata.nasa.gov/wmts/epsg3857/nrt`. Empty turns the satellite layer off.
    pub gibs_wmts_base: String,
    /// `SATELLITE_CACHE_MAX_BYTES`: moka cache for satellite tiles. Default 128 MiB. Zero disables it.
    pub satellite_cache_max_bytes: u64,
    /// `ECCC_GEOMET_URL`: Environment and Climate Change Canada GeoMet WMS endpoint for `radar-na`.
    /// Default `https://geo.weather.gc.ca/geomet`. Empty disables `radar-na`.
    pub eccc_geomet_url: String,
    /// `RADAR_NA_ENABLED`: enable the ECCC North America 1 km radar proxy (`radar-na`). Default true.
    pub radar_na_enabled: bool,
    /// `RADAR_NA_CACHE_MAX_BYTES`: moka cache for `radar-na` and `precip-sat` tiles. Default 64 MiB.
    pub radar_na_cache_max_bytes: u64,
    /// `PRECIP_SAT_ENABLED`: enable NASA GIBS IMERG 30-min precipitation satellite proxy (`precip-sat`). Default true.
    pub precip_sat_enabled: bool,
    /// `ECCC_ALERTS_ENABLED`: merge ECCC Canadian weather alerts into `/api/alerts` and `/api/alerts/map`. Default true.
    pub eccc_alerts_enabled: bool,
    /// `ECCC_ALERTS_URL`: ECCC OGC API Features GeoJSON endpoint for weather alerts.
    pub eccc_alerts_url: String,
    /// `TRUSTED_PROXIES` (new): extra comma-separated IPs or CIDRs trusted for `X-Forwarded-For`,
    /// in addition to the private ranges and loopback.
    pub trusted_proxies_extra: String,
    /// `RAINVIEWER_PUBLIC_HOST`: optional absolute origin (e.g. `https://radar.example.com`) returned
    /// in `/public/weather-maps.json`. When unset, derived from forwarded/host headers.
    pub rainviewer_public_host: Option<String>,
    /// `OTLP_UPSTREAM`: OTLP/HTTP collector base for `/api/telemetry/v1/*`. Empty turns the relay off.
    pub otlp_upstream: String,
    /// `TELEMETRY_TOKEN`: bearer token the relay requires when set. Default empty (no token).
    pub telemetry_token: String,
    /// `TELEMETRY_RATE_PER_MIN`: relay requests per minute per client. Default 60.
    pub telemetry_rate_per_min: f64,
    /// `TELEMETRY_RATE_BURST`: relay bucket size per client. Default 20.
    pub telemetry_rate_burst: f64,
}

impl Config {
    /// Read every setting from the process environment.
    ///
    /// # Errors
    /// Fails when a numeric variable is set to a value that does not parse, or when
    /// `LISTEN_ADDR` is not a socket address.
    pub fn from_env() -> Result<Self> {
        let listen = str_var("LISTEN_ADDR", "0.0.0.0:8080");
        let listen_addr: SocketAddr = listen
            .parse()
            .with_context(|| format!("LISTEN_ADDR is not a socket address: {listen}"))?;
        let signing_key = std::env::var("WORKFLOW_AUTH_SIGNING_KEY")
            .or_else(|_| std::env::var("WORKFLOW_API_SIGNING_KEY"))
            .unwrap_or_default();
        Ok(Self {
            listen_addr,
            tile_dir: env::path_var("TILE_DIR", "/data/tiles"),
            grid_dir: env::path_var("GRID_DIR", "/data/grids"),
            state_dir: env::path_var("STATE_DIR", "/data/state"),
            basemap_root: env::path_var("BASEMAP_ROOT", "/srv/basemap"),
            web_root: Some(str_var("WEB_ROOT", ""))
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            web_analytics_origin: str_var("WEB_ANALYTICS_ORIGIN", ""),
            pmtiles_path: env::path_var("BASEMAP_PMTILES", "/data/basemap.pmtiles"),
            pmtiles_recheck_s: pos_u64("BASEMAP_PMTILES_RECHECK_S", 10)?,
            open_meteo_base: str_var("OPEN_METEO_BASE", "https://api.open-meteo.com/v1/forecast"),
            open_meteo_marine_base: str_var(
                "OPEN_METEO_MARINE_BASE",
                "https://marine-api.open-meteo.com/v1/marine",
            ),
            noaa_coops_mdapi_base: str_var(
                "NOAA_COOPS_MDAPI_BASE",
                "https://api.tidesandcurrents.noaa.gov/mdapi/prod/webapi",
            )
            .trim_end_matches('/')
            .to_string(),
            noaa_coops_data_base: str_var(
                "NOAA_COOPS_DATA_BASE",
                "https://api.tidesandcurrents.noaa.gov/api/prod/datagetter",
            ),
            radar_archive_tile_base: str_var(
                "RADAR_ARCHIVE_TILE_BASE",
                "https://mesonet.agron.iastate.edu/cache/tile.py/1.0.0",
            )
            .trim_end_matches('/')
            .to_string(),
            mrms_max_age_s: env::int_var("MRMS_MAX_AGE_S", 600, 0, i64::MAX)?,
            forecast_ttl_s: pos_u64("FORECAST_TTL_S", 900)?,
            forecast_cache_max_bytes: pos_u64("FORECAST_CACHE_MAX_BYTES", 64 * MIB)?,
            wind_cache_max_bytes: pos_u64("WIND_CACHE_MAX_BYTES", 32 * MIB)?,
            nowcast_point_cache_max_bytes: pos_u64("NOWCAST_POINT_CACHE_MAX_BYTES", 16 * MIB)?,
            snow_cache_max_bytes: pos_u64("SNOW_CACHE_MAX_BYTES", 8 * MIB)?,
            rate_limit_rps: env::float_var("API_RATE_LIMIT_RPS", 20.0)?,
            rate_limit_burst: env::float_var("API_RATE_LIMIT_BURST", 60.0)?,
            workflow_routes_enabled: std::env::var("DISABLE_WORKFLOW_ROUTES").as_deref() != Ok("1"),
            workflow_signing_key: signing_key.into_bytes(),
            temporal_address: str_var("TEMPORAL_ADDRESS", "localhost:7233"),
            temporal_namespace: str_var("TEMPORAL_NAMESPACE", "default"),
            temporal_alerts_task_queue: str_var("TEMPORAL_ALERTS_TASK_QUEUE", "radar-ng-alerts"),
            llm_base_url: str_var("LLM_BASE_URL", "")
                .trim_end_matches('/')
                .to_string(),
            llm_api_key: str_var("LLM_API_KEY", ""),
            llm_model: str_var("LLM_MODEL", "qwen4-35b-a3b"),
            llm_timeout_s: env::float_var("LLM_TIMEOUT_S", 20.0)?,
            llm_max_concurrency: pos_u64("LLM_MAX_CONCURRENCY", 2)? as usize,
            briefing_ttl_s: pos_u64("BRIEFING_TTL_S", 600)?,
            llm_breaker_failures: pos_u64("LLM_BREAKER_FAILURES", 3)? as u32,
            llm_breaker_cooldown_s: pos_u64("LLM_BREAKER_COOLDOWN_S", 300)?,
            spc_outlook_base: str_var(
                "SPC_OUTLOOK_BASE",
                "https://www.spc.noaa.gov/products/outlook",
            ),
            spc_products_base: str_var("SPC_PRODUCTS_BASE", "https://www.spc.noaa.gov/products"),
            nws_point_alerts_url: str_var(
                "NWS_POINT_ALERTS_URL",
                "https://api.weather.gov/alerts/active",
            ),
            nws_alert_detail_base: str_var(
                "NWS_ALERT_DETAIL_BASE",
                "https://api.weather.gov/alerts",
            ),
            nws_user_agent: str_var("NWS_USER_AGENT", "(radar-ng, admin@example.com)"),
            alerts_ttl_s: pos_u64("ALERTS_TTL_S", 60)?,
            alerts_cache_max_bytes: pos_u64("ALERTS_CACHE_MAX_BYTES", 16 * MIB)?,
            nws_points_url: str_var("NWS_POINTS_URL", "https://api.weather.gov/points"),
            geocoder_url: str_var("GEOCODER_URL", "")
                .trim_end_matches('/')
                .to_string(),
            photon_url: str_var("PHOTON_URL", "").trim_end_matches('/').to_string(),
            geocode_ttl_s: pos_u64("GEOCODE_TTL_S", 86_400)?,
            geocode_cache_max_bytes: pos_u64("GEOCODE_CACHE_MAX_BYTES", 8 * MIB)?,
            places_timeout_s: env::float_var("PLACES_UPSTREAM_TIMEOUT_S", 6.0)?,
            usgs_imagery_base: str_var("USGS_IMAGERY_BASE", "https://basemap.nationalmap.gov")
                .trim_end_matches('/')
                .to_string(),
            basemap_tiles_upstream: str_var("BASEMAP_TILES_UPSTREAM", "http://basemap:8081")
                .trim_end_matches('/')
                .to_string(),
            imagery_cache_max_bytes: pos_u64("IMAGERY_CACHE_MAX_BYTES", 128 * MIB)?,
            imagery_cache_dir: Some(str_var("IMAGERY_CACHE_DIR", ""))
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            imagery_disk_max_bytes: pos_u64(
                "IMAGERY_DISK_MAX_BYTES",
                crate::imagery_cache::DEFAULT_DISK_MAX_BYTES as i64,
            )?,
            imagery_fresh_s: pos_u64(
                "IMAGERY_FRESH_S",
                crate::imagery_cache::DEFAULT_FRESH_S as i64,
            )?,
            imagery_not_found_ttl_s: pos_u64(
                "IMAGERY_NOT_FOUND_TTL_S",
                crate::imagery_cache::DEFAULT_NOT_FOUND_TTL_S as i64,
            )?,
            imagery_inactive_s: pos_u64(
                "IMAGERY_INACTIVE_S",
                crate::imagery_cache::DEFAULT_INACTIVE_S as i64,
            )?,
            gibs_wmts_base: str_var(
                "GIBS_WMTS_BASE",
                "https://gibs.earthdata.nasa.gov/wmts/epsg3857/nrt",
            )
            .trim_end_matches('/')
            .to_string(),
            satellite_cache_max_bytes: pos_u64("SATELLITE_CACHE_MAX_BYTES", 128 * MIB)?,
            eccc_geomet_url: str_var("ECCC_GEOMET_URL", "https://geo.weather.gc.ca/geomet")
                .trim_end_matches('/')
                .to_string(),
            radar_na_enabled: std::env::var("RADAR_NA_ENABLED").as_deref() != Ok("0"),
            radar_na_cache_max_bytes: pos_u64("RADAR_NA_CACHE_MAX_BYTES", 64 * MIB)?,
            precip_sat_enabled: std::env::var("PRECIP_SAT_ENABLED").as_deref() != Ok("0"),
            eccc_alerts_enabled: std::env::var("ECCC_ALERTS_ENABLED").as_deref() != Ok("0"),
            eccc_alerts_url: str_var(
                "ECCC_ALERTS_URL",
                "https://api.weather.gc.ca/collections/weather-alerts/items?f=json&limit=2000",
            ),
            trusted_proxies_extra: str_var("TRUSTED_PROXIES", ""),
            rainviewer_public_host: Some(
                str_var("RAINVIEWER_PUBLIC_HOST", "")
                    .trim()
                    .trim_end_matches('/')
                    .to_string(),
            )
            .filter(|v| !v.is_empty()),
            otlp_upstream: str_var("OTLP_UPSTREAM", "")
                .trim()
                .trim_end_matches('/')
                .to_string(),
            telemetry_token: str_var("TELEMETRY_TOKEN", "").trim().to_string(),
            telemetry_rate_per_min: env::float_var("TELEMETRY_RATE_PER_MIN", 60.0)?,
            telemetry_rate_burst: env::float_var("TELEMETRY_RATE_BURST", 20.0)?,
        })
    }

    /// A configuration with every upstream and directory at its default, for tests.
    /// Callers overwrite the fields they need.
    #[must_use]
    pub fn defaults_for(state_dir: PathBuf, grid_dir: PathBuf, tile_dir: PathBuf) -> Self {
        Self {
            listen_addr: "127.0.0.1:8080".parse().expect("static address"),
            tile_dir,
            grid_dir,
            state_dir,
            basemap_root: PathBuf::from("/srv/basemap"),
            web_root: None,
            web_analytics_origin: String::new(),
            pmtiles_path: PathBuf::from("/data/basemap.pmtiles"),
            pmtiles_recheck_s: 10,
            open_meteo_base: "https://api.open-meteo.com/v1/forecast".into(),
            open_meteo_marine_base: "https://marine-api.open-meteo.com/v1/marine".into(),
            noaa_coops_mdapi_base: "https://api.tidesandcurrents.noaa.gov/mdapi/prod/webapi".into(),
            noaa_coops_data_base: "https://api.tidesandcurrents.noaa.gov/api/prod/datagetter"
                .into(),
            radar_archive_tile_base: "https://mesonet.agron.iastate.edu/cache/tile.py/1.0.0".into(),
            mrms_max_age_s: 600,
            forecast_ttl_s: 900,
            forecast_cache_max_bytes: 64 << 20,
            wind_cache_max_bytes: 32 << 20,
            nowcast_point_cache_max_bytes: 16 << 20,
            snow_cache_max_bytes: 8 << 20,
            rate_limit_rps: 20.0,
            rate_limit_burst: 60.0,
            workflow_routes_enabled: true,
            workflow_signing_key: Vec::new(),
            temporal_address: "localhost:7233".into(),
            temporal_namespace: "default".into(),
            temporal_alerts_task_queue: "radar-ng-alerts".into(),
            llm_base_url: String::new(),
            llm_api_key: String::new(),
            llm_model: "qwen4-35b-a3b".into(),
            llm_timeout_s: 20.0,
            llm_max_concurrency: 2,
            briefing_ttl_s: 600,
            llm_breaker_failures: 3,
            llm_breaker_cooldown_s: 300,
            nws_point_alerts_url: "https://api.weather.gov/alerts/active".into(),
            spc_outlook_base: "https://www.spc.noaa.gov/products/outlook".into(),
            spc_products_base: "https://www.spc.noaa.gov/products".into(),
            nws_alert_detail_base: "https://api.weather.gov/alerts".into(),
            nws_user_agent: "(radar-ng, admin@example.com)".into(),
            alerts_ttl_s: 60,
            alerts_cache_max_bytes: 16 << 20,
            nws_points_url: "https://api.weather.gov/points".into(),
            geocoder_url: String::new(),
            photon_url: String::new(),
            geocode_ttl_s: 86_400,
            geocode_cache_max_bytes: 8 << 20,
            places_timeout_s: 6.0,
            usgs_imagery_base: "https://basemap.nationalmap.gov".into(),
            basemap_tiles_upstream: String::new(),
            imagery_cache_max_bytes: 0,
            imagery_cache_dir: None,
            imagery_disk_max_bytes: crate::imagery_cache::DEFAULT_DISK_MAX_BYTES,
            imagery_fresh_s: crate::imagery_cache::DEFAULT_FRESH_S,
            imagery_not_found_ttl_s: crate::imagery_cache::DEFAULT_NOT_FOUND_TTL_S,
            imagery_inactive_s: crate::imagery_cache::DEFAULT_INACTIVE_S,
            gibs_wmts_base: String::new(),
            satellite_cache_max_bytes: 0,
            eccc_geomet_url: String::new(),
            radar_na_enabled: false,
            radar_na_cache_max_bytes: 0,
            precip_sat_enabled: false,
            eccc_alerts_enabled: false,
            eccc_alerts_url: String::new(),
            trusted_proxies_extra: String::new(),
            rainviewer_public_host: None,
            otlp_upstream: String::new(),
            telemetry_token: String::new(),
            telemetry_rate_per_min: 60.0,
            telemetry_rate_burst: 20.0,
        }
    }
}

/// A string variable that keeps an empty value (`std::env::var` with a default).
fn str_var(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

/// A non-negative integer variable with the strict `radar_core::env` parser.
fn pos_u64(name: &str, default: i64) -> Result<u64> {
    let v = env::int_var(name, default, 0, i64::MAX)?;
    u64::try_from(v).context("negative value")
}
