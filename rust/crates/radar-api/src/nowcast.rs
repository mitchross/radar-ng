//! `GET /api/nowcast/{lat}/{lon}` and `GET /api/nowcast/skill` (spec 5.4, 5.5).
//!
//! The point body is cached per `(run_id, lat3, lon3)` **without** `skill`. Every response then
//! merges the current headline in, so the skill can change without invalidating the body. The
//! skill summary is a single-entry snapshot. It is re-read only when the skill log file changes or
//! when its oldest counted entry leaves the window, so it always equals a fresh summary.
//!
//! Each point may carry `precip_class` (rain, snow, mix or ice): the class of the echoes near the
//! point in the observed frame the run holds still. Old clients ignore it.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;
use axum::extract::{Path as AxPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use radar_core::grid_dump::NOWCAST_INPUT_LAYER;
use radar_core::grid_read::{GridMeta, nearest_cell, nearest_grid_meta, read_meta};
use radar_core::ice::{MAX_OBSERVED_TYPE_DELTA, nearest_observed_types};
use radar_core::nowcast_skill::{self, Summary};
use radar_core::pycompat::{float_repr, is_falsy, py_str};
use radar_core::time::{parse_iso_as_utc, round_digits};
use serde_json::{Map, Value, json};

use crate::grid;
use crate::manifest::cached_manifest;
use crate::params::Issues;
use crate::respond;
use crate::state::AppState;

/// A published run is expired when none of its frames remains valid in the future.
pub(crate) fn run_expired(layer: &Value, now: DateTime<Utc>) -> bool {
    let Some(frames) = layer.get("frames").and_then(Value::as_array) else {
        return false;
    };
    !frames.is_empty()
        && !frames.iter().any(|frame| {
            frame
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(parse_iso_as_utc)
                .is_some_and(|valid| valid > now)
        })
}

/// Marshall-Palmer Z-R estimate in mm/h (spec 5.4): `0` below 5 dBZ, clamped to `[0, 300]`.
#[must_use]
pub fn dbz_to_rain_rate(dbz: f64) -> f64 {
    if dbz < 5.0 {
        return 0.0;
    }
    let z = 10f64.powf(dbz / 10.0);
    ((z / 200.0).powf(1.0 / 1.6)).clamp(0.0, 300.0)
}

/// The skill summary and its JSON form.
#[derive(Debug)]
pub struct Skill {
    /// The summary (for `/api/metrics`).
    pub summary: Summary,
    /// The summary as JSON (for the routes).
    pub value: Value,
}

/// Identity of the skill log (file metadata on disk, or Postgres revision when `RADAR_STATE_READ_PG=1`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum LogStamp {
    File {
        len: u64,
        modified: Option<SystemTime>,
        ino: u64,
    },
    Pg(i64),
}

fn log_stamp(path: &Path) -> Option<LogStamp> {
    if let Some(pg) = radar_core::state_pg::global().filter(|s| s.read_pg()) {
        return pg
            .get_revision_blocking(nowcast_skill::SKILL_FILE)
            .ok()
            .flatten()
            .map(LogStamp::Pg);
    }
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let ino = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let ino = 0;
    Some(LogStamp::File {
        len: meta.len(),
        modified: meta.modified().ok(),
        ino,
    })
}

const SKILL_CHECK_TTL: Duration = Duration::from_secs(15);

/// The cached summary, the log stamp it was read from, and when it stops being exact.
#[derive(Debug)]
pub struct SkillCache {
    stamp: Option<LogStamp>,
    expires: Option<DateTime<Utc>>,
    checked_at: Instant,
    skill: Arc<Skill>,
}

impl SkillCache {
    fn is_current(&self, stamp: Option<&LogStamp>, now: DateTime<Utc>) -> bool {
        self.stamp.as_ref() == stamp && self.expires.is_none_or(|t| now < t)
    }
}

/// The skill summary, from the cache or the skill log. Synchronous (stats and may read a file).
#[must_use]
pub fn skill_summary_blocking(state: &AppState) -> Arc<Skill> {
    let now = Utc::now();
    let pg_backed = radar_core::state_pg::global().is_some_and(|s| s.read_pg());
    if pg_backed
        && let Some(cached) = lock(&state.skill).as_ref()
        && cached.checked_at.elapsed() < SKILL_CHECK_TTL
        && cached.expires.is_none_or(|t| now < t)
    {
        return cached.skill.clone();
    }
    let path = nowcast_skill::skill_path(&state.config.state_dir);
    // Stat before reading, so a rewrite during the read is picked up by the next call.
    let stamp = log_stamp(&path);
    if let Some(cached) = lock(&state.skill).as_mut()
        && cached.is_current(stamp.as_ref(), now)
    {
        cached.checked_at = Instant::now();
        return cached.skill.clone();
    }
    let log = nowcast_skill::read_log(&state.config.state_dir, &state.skill_cfg);
    let summary = nowcast_skill::summarize(&log, now, None, &state.skill_cfg);
    let expires = nowcast_skill::summary_expiry(&log, now, None, &state.skill_cfg);
    let value = serde_json::to_value(&summary).unwrap_or(Value::Null);
    let skill = Arc::new(Skill { summary, value });
    *lock(&state.skill) = Some(SkillCache {
        stamp,
        expires,
        checked_at: Instant::now(),
        skill: skill.clone(),
    });
    skill
}

/// The skill summary without blocking the runtime.
pub async fn skill_summary(state: &AppState) -> Arc<Skill> {
    let st = state.clone();
    crate::traces::dependency(
        "Read nowcast skill",
        tokio::task::spawn_blocking(move || skill_summary_blocking(&st)),
        Result::is_err,
    )
    .await
    .unwrap_or_else(|_| {
        let log = nowcast_skill::SkillLog::empty(&state.skill_cfg);
        let summary = nowcast_skill::summarize(&log, Utc::now(), None, &state.skill_cfg);
        let value = serde_json::to_value(&summary).unwrap_or(Value::Null);
        Arc::new(Skill { summary, value })
    })
}

/// The headline (`summary.headline`, or `null`).
#[must_use]
pub fn headline(summary: &Value) -> Value {
    summary.get("headline").cloned().unwrap_or(Value::Null)
}

/// Result of a point lookup: the JSON body and its `Cache-Control` max-age.
pub struct PointResult {
    /// The body, with `skill` already merged when the status is ok or degraded.
    pub body: Value,
    /// `max-age` for the response (30 for ok, 15 for unavailable).
    pub max_age: u64,
}

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Read `STATE_DIR/nowcast-status.json` if it parses to an object.
fn read_status(state: &AppState) -> Option<Map<String, Value>> {
    let bytes = radar_core::state_pg::read_doc_or_disk(
        &state.state_file("nowcast-status.json"),
        Some("nowcast-status.json"),
    )
    .ok()
    .flatten()?;
    match serde_json::from_slice::<Value>(&bytes).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

enum PointOutcome {
    Ready { encoded: Bytes, max_age: u64 },
    Cached { encoded: Bytes, max_age: u64 },
    Static(PointResult),
}

#[allow(
    clippy::result_large_err,
    reason = "the Err is the ready-made HTTP response; boxing it would add a deref for no gain on this cold path"
)]
async fn compute_nowcast_point(
    state: &AppState,
    lat: f64,
    lon: f64,
) -> Result<PointOutcome, Response> {
    state
        .metrics
        .counters
        .nowcast_point_requests_total
        .fetch_add(1, Ordering::Relaxed);
    let snap =
        crate::traces::dependency("Manifest cache", cached_manifest(state), Result::is_err).await?;
    let layer = snap
        .value
        .get("layers")
        .and_then(|l| l.get("nowcast"))
        .filter(|l| l.is_object());
    let frames: Vec<Value> = layer
        .and_then(|l| l.get("frames"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(layer) = layer.filter(|_| !frames.is_empty()) else {
        let st = state.clone();
        let status = tokio::task::spawn_blocking(move || read_status(&st))
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let reason = status
            .get("reason")
            .cloned()
            .unwrap_or_else(|| json!("no_frames"));
        let detail = status.get("detail").cloned().unwrap_or(Value::Null);
        return Ok(PointOutcome::Static(PointResult {
            body: json!({ "status": "unavailable", "reason": reason, "detail": detail, "points": [] }),
            max_age: 15,
        }));
    };

    // Check before the cache: a cached run can expire without a manifest update.
    if run_expired(layer, Utc::now()) {
        return Ok(PointOutcome::Static(PointResult {
            body: json!({"status": "unavailable", "reason": "nowcast_expired", "points": []}),
            max_age: 15,
        }));
    }

    let run_id = {
        let raw = layer
            .get("run_id")
            .filter(|v| !is_falsy(v))
            .or_else(|| layer.get("latest").filter(|v| !is_falsy(v)));
        raw.map_or_else(|| "unknown".to_string(), py_str)
    };
    let glat = round_digits(lat, 3);
    let glon = round_digits(lon, 3);
    let cache_key = (run_id.clone(), float_repr(glat), float_repr(glon));

    if let Some(hit) = state.nowcast_cache.get(&cache_key).await {
        state
            .metrics
            .counters
            .nowcast_point_cache_hits_total
            .fetch_add(1, Ordering::Relaxed);
        return Ok(PointOutcome::Cached {
            encoded: hit,
            max_age: 30,
        });
    }

    // Coalesce concurrent cold misses for the same `(run_id, lat3, lon3)` without caching
    // transient `unavailable` responses.
    let mut requests: Vec<(String, Option<String>)> = Vec::new();
    for frame in &frames {
        let Some(obj) = frame.as_object() else {
            continue;
        };
        let Some(ts) = obj.get("timestamp").filter(|v| !is_falsy(v)) else {
            continue;
        };
        let grid_key = obj
            .get("grid_key")
            .and_then(Value::as_str)
            .map(str::to_string);
        requests.push((py_str(ts), grid_key));
    }
    let state_cl = state.clone();
    let built = state
        .nowcast_cache
        .try_get_with(cache_key, async move {
            let dir = state_cl.config.grid_dir.clone();
            let anchor = parse_iso_as_utc(&run_id);
            let meta_cache = state_cl.grid_meta_cache.clone();
            // Distinct cold points share this bound, so they can't fill the blocking pool.
            let _permit = cold_point_permits()
                .acquire()
                .await
                .map_err(|_| NotCached::Unavailable(warming_up(layer)))?;

            let leads = requests.len();
            let mut set = tokio::task::JoinSet::new();
            for (idx, (ts, key)) in requests.into_iter().enumerate() {
                let d = dir.clone();
                let mc = meta_cache.clone();
                set.spawn_blocking(move || {
                    (
                        idx,
                        grid::sample_point_cached(
                            &mc,
                            &d,
                            "nowcast",
                            &ts,
                            glat,
                            glon,
                            key.as_deref(),
                        ),
                    )
                });
            }
            let class_dir = dir.clone();
            let class_task = tokio::task::spawn_blocking(move || {
                anchor.and_then(|t| point_class(&class_dir, &input_layer(), t, glat, glon))
            });

            // A failed job leaves its slot empty, so later leads keep their own timestamps.
            let mut samples: Vec<Option<Value>> = vec![None; leads];
            while let Some(res) = set.join_next().await {
                if let Ok((idx, sample)) = res {
                    samples[idx] = Some(sample);
                }
            }
            let class = class_task.await.ok().flatten();
            let Assembled {
                points,
                missing,
                out_of_bounds,
            } = assemble_points(&frames, samples, class);

            if points.is_empty() {
                let reason = if out_of_bounds > 0 && out_of_bounds == missing {
                    "out_of_bounds"
                } else {
                    "grids_warming_up"
                };
                return Err(NotCached::Unavailable(PointResult {
                    body: json!({
                        "status": "unavailable",
                        "reason": reason,
                        "issued_at": layer.get("run_id").cloned().unwrap_or(Value::Null),
                        "points": [],
                    }),
                    max_age: 15,
                }));
            }

            let spatial = frames
                .iter()
                .filter_map(Value::as_object)
                .filter_map(|f| f.get("spatial_resolution_km").filter(|v| !v.is_null()))
                .next()
                .cloned()
                .unwrap_or(Value::Null);
            let body = json!({
                "status": if missing == 0 { "ok" } else { "degraded" },
                "source": "mrms-nowcast",
                "method": layer.get("method").cloned().unwrap_or(Value::Null),
                "issued_at": layer.get("run_id").cloned().unwrap_or(Value::Null),
                "horizon_minutes": layer.get("horizon_minutes").cloned().unwrap_or(json!(60)),
                "step_minutes": layer.get("step_minutes").cloned().unwrap_or(json!(5)),
                "spatial_resolution_km": spatial,
                "latitude": glat,
                "longitude": glon,
                "points": points,
            });
            let encoded = respond::encode(&body);
            // Leads that failed for a reason other than the point's position may come back.
            if missing > out_of_bounds {
                return Err(NotCached::Incomplete(encoded));
            }
            Ok::<_, NotCached>(encoded)
        })
        .await;

    match built {
        Ok(encoded) => Ok(PointOutcome::Ready {
            encoded,
            max_age: 30,
        }),
        Err(err) => Ok(match err.as_ref() {
            NotCached::Incomplete(encoded) => PointOutcome::Ready {
                encoded: encoded.clone(),
                max_age: 15,
            },
            NotCached::Unavailable(res) => PointOutcome::Static(PointResult {
                body: res.body.clone(),
                max_age: res.max_age,
            }),
        }),
    }
}

/// A nowcast point body that must not enter the point cache.
enum NotCached {
    Unavailable(PointResult),
    /// Some leads failed for a reason that may clear up.
    Incomplete(Bytes),
}

fn warming_up(layer: &Value) -> PointResult {
    PointResult {
        body: json!({
            "status": "unavailable",
            "reason": "grids_warming_up",
            "issued_at": layer.get("run_id").cloned().unwrap_or(Value::Null),
            "points": [],
        }),
        max_age: 15,
    }
}

/// Cold point computations that may sample at once, across all points.
fn cold_point_permits() -> &'static tokio::sync::Semaphore {
    static PERMITS: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    PERMITS.get_or_init(|| {
        let n = radar_core::env::var("NOWCAST_POINT_COLD_CONCURRENCY")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(4);
        tokio::sync::Semaphore::new(n)
    })
}

struct Assembled {
    points: Vec<Value>,
    missing: usize,
    out_of_bounds: usize,
}

/// Pair each timestamped frame with the sample at its own index; `None` counts as missing.
fn assemble_points(
    frames: &[Value],
    samples: Vec<Option<Value>>,
    class: Option<&'static str>,
) -> Assembled {
    let mut points: Vec<Value> = Vec::new();
    let mut missing = 0usize;
    let mut out_of_bounds = 0usize;
    let timestamped = frames
        .iter()
        .filter_map(Value::as_object)
        .filter(|o| o.get("timestamp").is_some_and(|t| !is_falsy(t)));
    for (obj, sample) in timestamped.zip(samples) {
        let Some(sample) = sample else {
            missing += 1;
            continue;
        };
        if sample.get("ok") != Some(&Value::Bool(true)) {
            missing += 1;
            if sample.get("reason") == Some(&json!("out_of_bounds")) {
                out_of_bounds += 1;
            }
            continue;
        }
        let dbz = sample.get("value").and_then(Value::as_f64);
        let mut point = json!({
            "timestamp": py_str(obj.get("timestamp").unwrap_or(&Value::Null)),
            "lead_minutes": obj.get("lead_minutes").cloned().unwrap_or(Value::Null),
            "dbz": dbz,
            "precipitation_mm_h": dbz.map_or_default(dbz_to_rain_rate),
        });
        if let Some(class) = class {
            point["precip_class"] = json!(class);
        }
        points.push(point);
    }
    Assembled {
        points,
        missing,
        out_of_bounds,
    }
}

/// The nowcast point for a validated `(lat, lon)`. Shared by the route and the briefing.
///
/// # Errors
/// Returns the 503 response when the manifest is unreadable and has no last-good copy.
#[allow(
    clippy::result_large_err,
    reason = "the Err is the ready-made HTTP response; boxing it would add a deref at about 50 call sites for no gain on this cold path"
)]
pub async fn nowcast_point(state: &AppState, lat: f64, lon: f64) -> Result<PointResult, Response> {
    match crate::traces::dependency(
        "Nowcast point",
        compute_nowcast_point(state, lat, lon),
        Result::is_err,
    )
    .await?
    {
        PointOutcome::Static(res) => Ok(res),
        PointOutcome::Ready { encoded, max_age } | PointOutcome::Cached { encoded, max_age } => {
            let body = serde_json::from_slice::<Value>(&encoded).unwrap_or(Value::Null);
            Ok(PointResult {
                body: with_skill(body, state).await,
                max_age,
            })
        }
    }
}

fn splice_skill_bytes(cached: &Bytes, headline_val: &Value) -> Bytes {
    if let Some(idx) = cached.iter().rposition(|&b| b == b'}') {
        let mut out = Vec::with_capacity(cached.len() + 64);
        out.extend_from_slice(&cached[..idx]);
        let has_fields = cached[..idx]
            .iter()
            .any(|&b| b != b'{' && !b.is_ascii_whitespace());
        if has_fields {
            out.extend_from_slice(b",");
        }
        out.extend_from_slice(b"\"skill\":");
        if let Ok(h_bytes) = serde_json::to_vec(headline_val) {
            out.extend_from_slice(&h_bytes);
        } else {
            out.extend_from_slice(b"null");
        }
        out.push(b'}');
        return Bytes::from(out);
    }
    cached.clone()
}

/// Search radius for the echoes that set a point's class: about how far an echo moves in the
/// nowcast hour.
pub const CLASS_RADIUS_KM: f64 = 30.0;
/// Echoes weaker than this do not vote. It is near the clients' snow start threshold
/// (`SNOW_START_IN_HR`) and skips virga, which PrecipFlag files as "no precipitation" (rain).
pub const CLASS_ECHO_DBZ: f32 = 15.0;
/// A winter class wins with at least 1 / this share of the votes. PrecipFlag files echoes that do
/// not reach the ground as rain, and ahead of the 2025-01-06 Washington snow they outnumbered snow.
pub const WINTER_SHARE_DEN: usize = 3;
/// Class names by code, as the typed tiles use them (`radar_tiler::typed::TYPE_CLASSES`).
pub const CLASS_NAMES: [&str; 4] = ["rain", "snow", "mix", "ice"];

/// The grid layer the nowcast reads its observed dBZ from (as `radar_core::grid_dump::GridConfig`).
fn input_layer() -> String {
    radar_core::env::var("NOWCAST_GRID_INPUT_LAYER").unwrap_or_else(|| NOWCAST_INPUT_LAYER.into())
}

/// The class of the echoes within [`CLASS_RADIUS_KM`] of the point, in the observed class and dBZ
/// dumps nearest the run `anchor`: the most voted winter class when it has a [`WINTER_SHARE_DEN`]
/// share, else rain. `None` without both dumps or without an echo near the point.
#[must_use]
pub fn point_class(
    grid_dir: &Path,
    input_layer: &str,
    anchor: DateTime<Utc>,
    lat: f64,
    lon: f64,
) -> Option<&'static str> {
    let mut types = Dump::open(&nearest_observed_types(grid_dir, anchor)?)?;
    let mut echo = Dump::open(&nearest_grid_meta(
        grid_dir,
        input_layer,
        anchor,
        MAX_OBSERVED_TYPE_DELTA,
    )?)?;
    let m = types.meta.clone();
    let (row, col) = nearest_cell(&m, lat, lon)?;
    let dlat = (m.lat_max - m.lat_min) / (m.height - 1) as f64;
    let dlon = (m.lon_max - m.lon_min) / (m.width - 1) as f64;
    let km_lat = 111.2;
    let km_lon = km_lat * lat.to_radians().cos().max(0.01);
    let reach_r = (CLASS_RADIUS_KM / (km_lat * dlat)).ceil() as usize;
    let reach_c = (CLASS_RADIUS_KM / (km_lon * dlon)).ceil() as usize;
    let (c0, c1) = (
        col.saturating_sub(reach_c),
        (col + reach_c).min(m.width - 1),
    );
    let (r0, r1) = (
        row.saturating_sub(reach_r),
        (row + reach_r).min(m.height - 1),
    );
    types.prefetch_s3_window(r0, r1);
    let lat_hi = m.lat_max - r0 as f64 * dlat;
    let lat_lo = m.lat_max - r1 as f64 * dlat;
    if let (Some((er_a, _)), Some((er_b, _))) = (
        nearest_cell(&echo.meta, lat_hi, echo.meta.lon_min),
        nearest_cell(&echo.meta, lat_lo, echo.meta.lon_min),
    ) {
        echo.prefetch_s3_window(er_a.min(er_b), er_a.max(er_b));
    }
    let mut votes = [0usize; 4];
    for r in r0..=r1 {
        let cell_lat = m.lat_max - r as f64 * dlat;
        let classes = types.row_span(r, c0, c1)?;
        let lon0 = (m.lon_min + c0 as f64 * dlon).clamp(echo.meta.lon_min, echo.meta.lon_max);
        let lon1 = (m.lon_min + c1 as f64 * dlon).clamp(echo.meta.lon_min, echo.meta.lon_max);
        let Some((er, ec0)) = nearest_cell(&echo.meta, cell_lat, lon0) else {
            continue;
        };
        let Some((_, ec1)) = nearest_cell(&echo.meta, cell_lat, lon1) else {
            continue;
        };
        let (elo, ehi) = if ec0 <= ec1 { (ec0, ec1) } else { (ec1, ec0) };
        let Some(echo_row) = echo.row_span(er, elo, ehi) else {
            continue;
        };
        for (c, class) in (c0..=c1).zip(classes) {
            let cell_lon = m.lon_min + c as f64 * dlon;
            let (dy, dx) = ((cell_lat - lat) * km_lat, (cell_lon - lon) * km_lon);
            if dy.hypot(dx) > CLASS_RADIUS_KM || !(0.0..=3.0).contains(&class) {
                continue;
            }
            let Some((_, ec)) = nearest_cell(&echo.meta, cell_lat, cell_lon) else {
                continue;
            };
            if let Some(&dbz) = ec.checked_sub(elo).and_then(|i| echo_row.get(i))
                && dbz.is_finite()
                && dbz >= CLASS_ECHO_DBZ
            {
                votes[class.round() as usize] += 1;
            }
        }
    }
    let total: usize = votes.iter().sum();
    // `max_by_key` keeps the last maximum, so walk backwards: a tie goes to the lower code.
    let winter = (1..votes.len()).rev().max_by_key(|&i| votes[i])?;
    let class = if votes[winter] > 0 && votes[winter] * WINTER_SHARE_DEN >= total {
        winter
    } else {
        0
    };
    (total > 0).then_some(CLASS_NAMES[class])
}

struct S3Window {
    r0: usize,
    r1: usize,
    data: Vec<f32>,
}

enum DumpBacking {
    File(File),
    S3(std::path::PathBuf),
    S3Prefetched(S3Window),
}

/// A grid dump read a few cells at a time.
struct Dump {
    meta: GridMeta,
    backing: DumpBacking,
}

impl Dump {
    fn open(meta_path: &Path) -> Option<Self> {
        let meta = read_meta(meta_path).ok()?;
        if meta.height < 2 || meta.width < 2 {
            return None;
        }
        let bin = meta_path.parent()?.join(&meta.data_file);
        let backing = if radar_core::object_store::read_grids_s3() {
            if !radar_core::grid_read::grid_file_exists(&bin) {
                return None;
            }
            DumpBacking::S3(bin)
        } else {
            DumpBacking::File(File::open(bin).ok()?)
        };
        Some(Self { meta, backing })
    }

    fn prefetch_s3_window(&mut self, r0: usize, r1: usize) {
        let DumpBacking::S3(ref path) = self.backing else {
            return;
        };
        if r1 < r0 || r1 >= self.meta.height {
            return;
        }
        let offset = (r0 * self.meta.width * 4) as u64;
        let len = (r1 + 1 - r0) * self.meta.width * 4;
        if let Ok(buf) = radar_core::grid_read::read_grid_range(path, offset, len) {
            let data = buf
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            self.backing = DumpBacking::S3Prefetched(S3Window { r0, r1, data });
        }
    }

    /// Cells `c0..=c1` of row `r`.
    fn row_span(&self, r: usize, c0: usize, c1: usize) -> Option<Vec<f32>> {
        let len = (c1 + 1 - c0) * 4;
        let offset = ((r * self.meta.width + c0) * 4) as u64;
        match &self.backing {
            DumpBacking::S3Prefetched(win) if r >= win.r0 && r <= win.r1 => {
                let start = (r - win.r0) * self.meta.width + c0;
                let end = start + (c1 + 1 - c0);
                win.data.get(start..end).map(str_or_slice_to_vec)
            }
            DumpBacking::S3Prefetched(_) => None,
            DumpBacking::File(file) => {
                let mut buf = vec![0u8; len];
                file.read_exact_at(&mut buf, offset).ok()?;
                Some(
                    buf.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b))
                        .collect(),
                )
            }
            DumpBacking::S3(path) => {
                let buf = radar_core::grid_read::read_grid_range(path, offset, len).ok()?;
                Some(
                    buf.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b))
                        .collect(),
                )
            }
        }
    }
}

fn str_or_slice_to_vec(s: &[f32]) -> Vec<f32> {
    s.to_vec()
}

/// Append the current skill headline to a body as its last key.
async fn with_skill(mut body: Value, state: &AppState) -> Value {
    let skill = skill_summary(state).await;
    if let Some(map) = body.as_object_mut() {
        map.insert("skill".into(), headline(&skill.value));
    }
    body
}

/// `GET /api/nowcast/{lat}/{lon}`.
pub async fn get_nowcast_point(
    State(state): State<AppState>,
    AxPath((lat_raw, lon_raw)): AxPath<(String, String)>,
) -> Response {
    let mut issues = Issues::new();
    let lat = issues.float("path", "lat", Some(&lat_raw));
    let lon = issues.float("path", "lon", Some(&lon_raw));
    if let Err(resp) = issues.finish() {
        return resp;
    }
    let (Some(lat), Some(lon)) = (lat, lon) else {
        return respond::internal_error();
    };
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return respond::detail(StatusCode::UNPROCESSABLE_ENTITY, "lat/lon out of range");
    }
    match crate::traces::dependency(
        "Nowcast point",
        compute_nowcast_point(&state, lat, lon),
        Result::is_err,
    )
    .await
    {
        Ok(PointOutcome::Static(result)) => respond::json(
            StatusCode::OK,
            &result.body,
            Some(&respond::public_max_age(result.max_age)),
        ),
        Ok(
            PointOutcome::Ready { encoded, max_age } | PointOutcome::Cached { encoded, max_age },
        ) => {
            let skill = skill_summary(&state).await;
            let body = splice_skill_bytes(&encoded, &headline(&skill.value));
            respond::json_bytes(
                StatusCode::OK,
                body,
                Some(&respond::public_max_age(max_age)),
            )
        }
        Err(resp) => resp,
    }
}

/// `GET /api/nowcast/skill`.
pub async fn get_nowcast_skill(State(state): State<AppState>) -> Response {
    let skill = skill_summary(&state).await;
    respond::json(
        StatusCode::OK,
        &skill.value,
        Some(&respond::public_max_age(30)),
    )
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marshall_palmer_matches_spec_formula() {
        assert_eq!(dbz_to_rain_rate(4.9), 0.0);
        let r = dbz_to_rain_rate(30.0);
        // Z = 1000, R = (1000/200)^(1/1.6)
        assert!((r - 5f64.powf(1.0 / 1.6)).abs() < 1e-12);
        assert_eq!(dbz_to_rain_rate(200.0), 300.0);
    }

    /// Write a north-first 15x15 grid over 38.5..39.2 N, 77.4..76.7 W (0.05 degree cells).
    fn write(dir: &Path, layer: &str, ts: &str, f: impl Fn(f64, f64) -> f32) {
        use radar_core::grid_dump::{GridConfig, GridInput, write_grid};
        let lats: Vec<f64> = (0..15).map(|i| 39.2 - f64::from(i) * 0.05).collect();
        let lons: Vec<f64> = (0..15).map(|i| -77.4 + f64::from(i) * 0.05).collect();
        let data: Vec<f32> = lats
            .iter()
            .flat_map(|&la| lons.iter().map(move |&lo| (la, lo)))
            .map(|(la, lo)| f(la, lo))
            .collect();
        let cfg = GridConfig::with_dir(dir);
        write_grid(&cfg, layer, ts, &GridInput::new(&data, &lats, &lons, "x")).unwrap();
    }

    #[test]
    fn point_class_is_the_class_most_nearby_echoes_have() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let anchor: DateTime<Utc> = "2025-01-06T05:20:00Z".parse().unwrap();
        let (lat, lon) = (38.85, -77.03);
        assert_eq!(point_class(dir, "in", anchor, lat, lon), None, "no dumps");
        // Snow to the west, rain far to the east; the point itself is dry.
        let ts = "2025-01-06T05:18:00+00:00";
        write(dir, "radar-type", ts, |_, lo| {
            f32::from(u8::from(lo < -77.1))
        });
        assert_eq!(point_class(dir, "in", anchor, lat, lon), None, "no dBZ");
        write(dir, "in", ts, |_, lo| {
            if lo < -77.1 {
                20.0
            } else if lo > -76.8 {
                35.0
            } else {
                f32::NAN
            }
        });
        assert_eq!(point_class(dir, "in", anchor, lat, lon), Some("snow"));
        // Virga (a weak echo filed as rain) over the point does not vote.
        write(dir, "in", ts, |_, lo| if lo < -77.1 { 20.0 } else { 10.0 });
        assert_eq!(point_class(dir, "in", anchor, lat, lon), Some("snow"));
        // Dumps older than the hold window are not used.
        let late = anchor + chrono::Duration::minutes(45);
        assert_eq!(point_class(dir, "in", late, lat, lon), None);
        // No echo near the point: no class.
        write(dir, "in", ts, |_, _| 3.0);
        assert_eq!(point_class(dir, "in", anchor, lat, lon), None);
    }

    #[test]
    fn point_class_needs_a_third_of_the_echoes_for_winter() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let ts = "2025-01-06T05:18:00+00:00";
        let anchor: DateTime<Utc> = "2025-01-06T05:20:00Z".parse().unwrap();
        let class = |types: fn(f64) -> f32| {
            write(dir, "radar-type", ts, move |la, _| types(la));
            point_class(dir, "in", anchor, 38.85, -77.05)
        };
        // Echo everywhere but the point's own row.
        write(dir, "in", ts, |la, _| {
            if (la - 38.85).abs() < 0.01 { 0.0 } else { 25.0 }
        });
        // Half mix: mix.
        assert_eq!(class(|la| if la > 38.85 { 0.0 } else { 2.0 }), Some("mix"));
        // One far row of mix: rain.
        assert_eq!(
            class(|la| if (la - 38.6).abs() < 0.01 { 2.0 } else { 0.0 }),
            Some("rain")
        );
        // Snow and ice tie: the lower code, snow.
        assert_eq!(class(|la| if la > 38.85 { 1.0 } else { 3.0 }), Some("snow"));
    }

    #[test]
    fn class_names_match_the_tiles() {
        assert_eq!(CLASS_NAMES, radar_tiler::typed::TYPE_CLASSES);
    }

    #[test]
    fn a_failed_middle_lead_keeps_later_leads_on_their_own_timestamps() {
        let frames = vec![
            json!({"timestamp": "t0", "lead_minutes": 0}),
            json!({"timestamp": "t5", "lead_minutes": 5}),
            json!({"timestamp": "t10", "lead_minutes": 10}),
        ];
        let ok = |v: f64| Some(json!({"ok": true, "value": v}));
        let got = assemble_points(&frames, vec![ok(20.0), None, ok(40.0)], None);
        let stamps: Vec<(&str, f64)> = got
            .points
            .iter()
            .map(|p| (p["timestamp"].as_str().unwrap(), p["dbz"].as_f64().unwrap()))
            .collect();
        assert_eq!(stamps, [("t0", 20.0), ("t10", 40.0)]);
        assert_eq!((got.missing, got.out_of_bounds), (1, 0));

        let oob = Some(json!({"ok": false, "reason": "out_of_bounds"}));
        let got = assemble_points(&frames, vec![oob.clone(), oob, ok(1.0)], Some("snow"));
        assert_eq!((got.missing, got.out_of_bounds), (2, 2));
        assert_eq!(got.points[0]["precip_class"], json!("snow"));
    }

    #[test]
    fn headline_is_null_when_absent() {
        assert_eq!(headline(&json!({"available": false})), Value::Null);
        assert_eq!(
            headline(&json!({"headline": {"pod": 0.8}})),
            json!({"pod": 0.8})
        );
    }
}
