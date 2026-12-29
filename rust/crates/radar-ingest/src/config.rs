//! Environment-driven configuration (spec §3). Tests build this explicitly with tempdirs.

use std::path::PathBuf;
use std::time::Duration;

use radar_core::env::{self, Paths};
use radar_core::grid_dump::GridConfig;
use radar_storms::StormConfig;

/// `HRRR_ENABLED_LAYERS` names that the pipeline knows. `radar-hrrr` is always enabled.
pub const HRRR_LAYERS: [&str; 12] = [
    "radar-hrrr",
    "temperature",
    "feels-like",
    "dewpoint",
    "humidity",
    "wind",
    "cape",
    "precip-type",
    "precip-accum",
    "cloud",
    "nice-day",
    "stargazing",
];

/// Layers whose tile trees are swept by `hrrr_cleanup` (spec §12.2 `HRRR_TILE_LAYERS`).
pub const HRRR_TILE_LAYERS: [&str; 12] = HRRR_LAYERS;

/// Default MRMS base URL.
pub const MRMS_BASE_URL: &str = "https://noaa-mrms-pds.s3.amazonaws.com";

/// Everything the ingest activities read from the environment (spec §3).
#[derive(Debug, Clone)]
pub struct IngestConfig {
    /// `STATE_DIR`, `GRID_DIR`, `TILE_DIR`.
    pub paths: Paths,
    /// `MRMS_TMP_ROOT` (default `/tmp/mrms_work`).
    pub mrms_tmp_root: PathBuf,
    /// `HRRR_TMP_ROOT` (default `/tmp/hrrr_work`).
    pub hrrr_tmp_root: PathBuf,
    /// Base URL of the MRMS bucket.
    pub mrms_base_url: String,
    /// Base URL of the HRRR bucket.
    pub hrrr_base_url: String,
    /// `MRMS_PREFIX` default.
    pub mrms_prefix_default: String,
    /// `LAYER_NAME` default.
    pub layer_name_default: String,
    /// `BACKLOG_PER_CYCLE` (default 3).
    pub backlog_per_cycle: usize,
    /// `NOWCAST_KICK_ENABLED == "1"`.
    pub nowcast_kick_enabled: bool,
    /// `NOWCAST_SCHEDULE_ID` (default `nowcast`).
    pub nowcast_schedule_id: String,
    /// `NOWCAST_KICK_TIMEOUT_S` (default 5).
    pub nowcast_kick_timeout: Duration,
    /// `NOWCAST_SCIENCE_GRID_MAX_CELLS` (default 7000000).
    pub nowcast_science_grid_max_cells: usize,
    /// `FORECAST_HOURS` (default 18).
    pub forecast_hours: u32,
    /// `EXTENDED_FORECAST_HOURS` (default 48).
    pub extended_forecast_hours: u32,
    /// `HRRR_ENABLED_LAYERS` after parsing; always contains `radar-hrrr`.
    pub hrrr_enabled_layers: Vec<String>,
    /// `HRRR_GRID_DUMP_STEP_DEG` (default 0.03).
    pub hrrr_grid_dump_step_deg: f64,
    /// `PALETTES` (default `classic`).
    pub palettes: Vec<String>,
    /// Grid retention and cell caps (`GRID_*`, `NOWCAST_INPUT_*`).
    pub grid: GridConfig,
    /// Storm thresholds (`STORM_*`).
    pub storms: StormConfig,
    /// `PACKED_TILES` (default on): write packed data tile buckets for the MRMS and HRRR layers.
    pub packed_tiles: bool,
    /// `GFS_RADAR_ENABLED` (default on): render GFS reflectivity at 1 km above ground as `radar-gfs`.
    pub gfs_radar_enabled: bool,
    /// `GFS_WIND_ENABLED` (default on): render GFS 10 m wind speed across North America as `wind-gfs`.
    pub gfs_wind_enabled: bool,
    /// `GFS_CLOUD_ENABLED` (default on): render GFS total cloud cover across North America as `cloud-gfs`.
    pub gfs_cloud_enabled: bool,
    /// `GFS_RADAR_FIRST_HOUR` (default 24): first GFS forecast hour rendered.
    pub gfs_radar_first_hour: u32,
    /// `GFS_RADAR_LAST_HOUR` (default 84): last GFS forecast hour rendered.
    pub gfs_radar_last_hour: u32,
    /// Base URL of the GFS bucket.
    pub gfs_base_url: String,
    /// `UV_ENABLED` (default on): render the NOAA/CPC UV Index forecast as `uv`.
    pub uv_enabled: bool,
    /// `UV_LAST_HOUR` (default 96): last UV forecast hour rendered (from f01).
    pub uv_last_hour: u32,
    /// Base URL of the UV Index product.
    pub uv_base_url: String,
    /// `TEMP_ANOMALY_ENABLED` (default on): render `temp-anomaly` once the normals store exists.
    pub temp_anomaly_enabled: bool,
    /// `MRMS_QPE_24H_ENABLED` (default off): render the `precip-24h` layer from MRMS 24-hour QPE.
    pub mrms_qpe_24h: bool,
    /// `MRMS_SEVERE_ENABLED` (default off): render the `hail-size`, `rotation-track` and `echo-top`
    /// layers from MRMS MESH, RotationTrack60min and EchoTop_18.
    pub mrms_severe: bool,
    /// `PRECIP_TYPE` (default on): color MRMS frames by precipitation type from PrecipFlag.
    pub precip_type: bool,
    /// `PRECIP_FLAG_PREFIX` (default `CONUS/PrecipFlag_00.00`).
    pub precip_flag_prefix: String,
    /// `WINTER_ENABLED` (default on): render the winter layers: NBM `snowfall-forecast` and
    /// `ice-forecast`, SNODAS `snow-depth`, NOHRSC `snowfall-24h` and WPC `snow-chance-1/4/8`.
    pub winter_enabled: bool,
    /// Base URL of the NBM bucket.
    pub nbm_base_url: String,
    /// Base URL of the SNODAS masked tars.
    pub snodas_base_url: String,
    /// Base URL of the NOHRSC snowfall analysis.
    pub nohrsc_base_url: String,
    /// Base URL of the WPC Probabilistic Precipitation Portal (CONUS).
    pub wpc_base_url: String,
}

impl IngestConfig {
    /// Read every knob from the environment with the spec defaults.
    pub fn from_env() -> anyhow::Result<Self> {
        let paths = Paths::from_env();
        let enabled_raw = env::var("HRRR_ENABLED_LAYERS").unwrap_or_else(|| "radar-hrrr".into());
        let hrrr_enabled_layers = parse_enabled_layers(&enabled_raw);
        let palettes = radar_tiler::palettes::parse_palette_names(env::var("PALETTES").as_deref());
        Ok(Self {
            mrms_tmp_root: env::path_var("MRMS_TMP_ROOT", "/tmp/mrms_work"),
            hrrr_tmp_root: env::path_var("HRRR_TMP_ROOT", "/tmp/hrrr_work"),
            mrms_base_url: MRMS_BASE_URL.to_string(),
            hrrr_base_url: radar_grib::hrrr::BASE_URL.to_string(),
            mrms_prefix_default: env::var("MRMS_PREFIX")
                .unwrap_or_else(|| "CONUS/MergedBaseReflectivityQC_00.50".into()),
            layer_name_default: env::var("LAYER_NAME").unwrap_or_else(|| "radar".into()),
            backlog_per_cycle: env::int_var_clamped("BACKLOG_PER_CYCLE", 3, 0, i64::MAX)? as usize,
            nowcast_kick_enabled: env::var("NOWCAST_KICK_ENABLED").unwrap_or_else(|| "1".into())
                == "1",
            nowcast_schedule_id: env::var("NOWCAST_SCHEDULE_ID")
                .unwrap_or_else(|| "nowcast".into()),
            nowcast_kick_timeout: Duration::from_secs(env::int_var_clamped(
                "NOWCAST_KICK_TIMEOUT_S",
                5,
                0,
                i64::MAX,
            )? as u64),
            nowcast_science_grid_max_cells: env::int_var_clamped(
                "NOWCAST_SCIENCE_GRID_MAX_CELLS",
                7_000_000,
                1,
                i64::MAX,
            )? as usize,
            forecast_hours: env::int_var_clamped("FORECAST_HOURS", 18, 1, i64::MAX)? as u32,
            extended_forecast_hours: env::int_var_clamped(
                "EXTENDED_FORECAST_HOURS",
                48,
                1,
                i64::MAX,
            )? as u32,
            hrrr_enabled_layers,
            hrrr_grid_dump_step_deg: env::float_var("HRRR_GRID_DUMP_STEP_DEG", 0.03)?,
            palettes,
            grid: GridConfig::from_env()?,
            storms: StormConfig::from_env()?,
            packed_tiles: env::bool_var("PACKED_TILES", true)?,
            gfs_radar_enabled: env::bool_var("GFS_RADAR_ENABLED", true)?,
            gfs_wind_enabled: env::bool_var("GFS_WIND_ENABLED", true)?,
            gfs_cloud_enabled: env::bool_var("GFS_CLOUD_ENABLED", true)?,
            gfs_radar_first_hour: env::int_var_clamped("GFS_RADAR_FIRST_HOUR", 24, 1, 120)? as u32,
            gfs_radar_last_hour: env::int_var_clamped("GFS_RADAR_LAST_HOUR", 84, 1, 120)? as u32,
            gfs_base_url: radar_grib::gfs::BASE_URL.to_string(),
            uv_enabled: env::bool_var("UV_ENABLED", true)?,
            uv_last_hour: env::int_var_clamped("UV_LAST_HOUR", 96, 1, 120)? as u32,
            uv_base_url: radar_grib::uvi::BASE_URL.to_string(),
            temp_anomaly_enabled: env::bool_var("TEMP_ANOMALY_ENABLED", true)?,
            mrms_qpe_24h: env::bool_var("MRMS_QPE_24H_ENABLED", false)?,
            mrms_severe: env::bool_var("MRMS_SEVERE_ENABLED", false)?,
            precip_type: env::bool_var("PRECIP_TYPE", true)?,
            precip_flag_prefix: env::var("PRECIP_FLAG_PREFIX")
                .unwrap_or_else(|| crate::precip_type::PRECIP_FLAG_PREFIX.into()),
            winter_enabled: env::bool_var("WINTER_ENABLED", true)?,
            nbm_base_url: radar_grib::nbm::BASE_URL.to_string(),
            snodas_base_url: crate::winter::snodas::BASE_URL.to_string(),
            nohrsc_base_url: crate::winter::nohrsc::BASE_URL.to_string(),
            wpc_base_url: crate::winter::wpc::BASE_URL.to_string(),
            paths,
        })
    }

    /// Config rooted at explicit directories, with spec defaults everywhere else. Used by tests.
    pub fn with_roots(paths: Paths, tmp_root: PathBuf) -> anyhow::Result<Self> {
        Ok(Self {
            grid: GridConfig::with_dir(paths.grid_dir.clone()),
            storms: StormConfig::from_lookup(|_| None)?,
            mrms_tmp_root: tmp_root.join("mrms"),
            hrrr_tmp_root: tmp_root.join("hrrr"),
            mrms_base_url: MRMS_BASE_URL.to_string(),
            hrrr_base_url: radar_grib::hrrr::BASE_URL.to_string(),
            mrms_prefix_default: "CONUS/MergedBaseReflectivityQC_00.50".into(),
            layer_name_default: "radar".into(),
            backlog_per_cycle: 3,
            nowcast_kick_enabled: false,
            nowcast_schedule_id: "nowcast".into(),
            nowcast_kick_timeout: Duration::from_secs(5),
            nowcast_science_grid_max_cells: 7_000_000,
            forecast_hours: 18,
            extended_forecast_hours: 48,
            hrrr_enabled_layers: vec!["radar-hrrr".into()],
            hrrr_grid_dump_step_deg: 0.03,
            palettes: vec!["classic".into()],
            packed_tiles: true,
            gfs_radar_enabled: true,
            gfs_wind_enabled: true,
            gfs_cloud_enabled: true,
            gfs_radar_first_hour: 24,
            gfs_radar_last_hour: 84,
            gfs_base_url: radar_grib::gfs::BASE_URL.to_string(),
            uv_enabled: true,
            uv_last_hour: 96,
            uv_base_url: radar_grib::uvi::BASE_URL.to_string(),
            temp_anomaly_enabled: true,
            mrms_qpe_24h: false,
            mrms_severe: false,
            precip_type: false,
            precip_flag_prefix: crate::precip_type::PRECIP_FLAG_PREFIX.into(),
            winter_enabled: true,
            nbm_base_url: radar_grib::nbm::BASE_URL.to_string(),
            snodas_base_url: crate::winter::snodas::BASE_URL.to_string(),
            nohrsc_base_url: crate::winter::nohrsc::BASE_URL.to_string(),
            wpc_base_url: crate::winter::wpc::BASE_URL.to_string(),
            paths,
        })
    }
}

/// Parse `HRRR_ENABLED_LAYERS`: comma list, `all` enables every layer, `radar-hrrr` always on.
pub fn parse_enabled_layers(raw: &str) -> Vec<String> {
    let names: Vec<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut out: Vec<String> = if names.contains(&"all") {
        HRRR_LAYERS.iter().map(|s| s.to_string()).collect()
    } else {
        names.iter().map(|s| s.to_string()).collect()
    };
    if !out.iter().any(|n| n == "radar-hrrr") {
        out.push("radar-hrrr".into());
    }
    out
}
