//! In-process counters and the `GET /api/metrics` text (spec 10.2).
//!
//! Counters bumped by name are plain atomics. The HTTP counters are keyed by
//! `(method, route template, status)` and by `(method, route template)` for durations. Route
//! labels are the matched template (`/api/forecast/{lat}/{lon}`) or `unmatched`, never a raw URL.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

const NUM_SHARDS: usize = 64;
static NEXT_SHARD: AtomicUsize = AtomicUsize::new(0);
std::thread_local! {
    static TLS_SHARD: usize = NEXT_SHARD.fetch_add(1, Ordering::Relaxed) & (NUM_SHARDS - 1);
}

const METHODS: [&str; 8] = [
    "GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "OPTIONS", "OTHER",
];

fn method_index(method: &str) -> usize {
    match method {
        "GET" => 0,
        "HEAD" => 1,
        "POST" => 2,
        "PUT" => 3,
        "DELETE" => 4,
        "PATCH" => 5,
        "OPTIONS" => 6,
        _ => 7,
    }
}

/// Named counters in the order `/api/metrics` prints them.
#[derive(Debug, Default)]
pub struct Counters {
    /// `forecast_requests_total`, counted before validation.
    pub forecast_requests_total: AtomicU64,
    /// `forecast_cache_hits_total`.
    pub forecast_cache_hits_total: AtomicU64,
    /// `forecast_upstream_errors_total`.
    pub forecast_upstream_errors_total: AtomicU64,
    /// `manifest_requests_total`.
    pub manifest_requests_total: AtomicU64,
    /// `nowcast_point_requests_total`.
    pub nowcast_point_requests_total: AtomicU64,
    /// `nowcast_point_cache_hits_total`.
    pub nowcast_point_cache_hits_total: AtomicU64,
    /// `rate_limited_requests_total`.
    pub rate_limited_requests_total: AtomicU64,
    /// `rainviewer_requests_total`.
    pub rainviewer_requests_total: AtomicU64,
    /// `rainviewer_tile_bytes_total`.
    pub rainviewer_tile_bytes_total: AtomicU64,
}

impl Counters {
    fn named(&self) -> [(&'static str, u64); 9] {
        [
            (
                "forecast_requests_total",
                self.forecast_requests_total.load(Ordering::Relaxed),
            ),
            (
                "forecast_cache_hits_total",
                self.forecast_cache_hits_total.load(Ordering::Relaxed),
            ),
            (
                "forecast_upstream_errors_total",
                self.forecast_upstream_errors_total.load(Ordering::Relaxed),
            ),
            (
                "manifest_requests_total",
                self.manifest_requests_total.load(Ordering::Relaxed),
            ),
            (
                "nowcast_point_requests_total",
                self.nowcast_point_requests_total.load(Ordering::Relaxed),
            ),
            (
                "nowcast_point_cache_hits_total",
                self.nowcast_point_cache_hits_total.load(Ordering::Relaxed),
            ),
            (
                "rate_limited_requests_total",
                self.rate_limited_requests_total.load(Ordering::Relaxed),
            ),
            (
                "rainviewer_requests_total",
                self.rainviewer_requests_total.load(Ordering::Relaxed),
            ),
            (
                "rainviewer_tile_bytes_total",
                self.rainviewer_tile_bytes_total.load(Ordering::Relaxed),
            ),
        ]
    }
}

/// Everything the registry holds. Uses thread-sharded HTTP stats so hot-path recording avoids
/// cross-core lock contention and repeat-hit String allocations while keeping `/api/metrics` exact.
#[derive(Debug)]
pub struct Metrics {
    /// Named counters.
    pub counters: Counters,
    shards: [Mutex<ShardStats>; NUM_SHARDS],
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            counters: Counters::default(),
            shards: std::array::from_fn(|_| Mutex::new(ShardStats::default())),
        }
    }
}

#[derive(Debug, Default)]
struct RouteStats {
    // Fast slots for common HTTP statuses: [200, 204, 304, 404, 502, 503].
    common: [u64; 6],
    extra: Vec<(u16, u64)>,
    duration_secs: f64,
}

impl RouteStats {
    fn bump(&mut self, status: u16, elapsed_secs: f64) {
        self.duration_secs += elapsed_secs;
        match status {
            200 => self.common[0] += 1,
            204 => self.common[1] += 1,
            304 => self.common[2] += 1,
            404 => self.common[3] += 1,
            502 => self.common[4] += 1,
            503 => self.common[5] += 1,
            other => {
                if let Some((_, count)) = self.extra.iter_mut().find(|(code, _)| *code == other) {
                    *count += 1;
                } else {
                    self.extra.push((other, 1));
                }
            }
        }
    }

    fn push_counts(
        &self,
        method: &'static str,
        path: &str,
        counts: &mut BTreeMap<(&'static str, String, u16), u64>,
    ) {
        const COMMON_CODES: [u16; 6] = [200, 204, 304, 404, 502, 503];
        for (idx, code) in COMMON_CODES.into_iter().enumerate() {
            let n = self.common[idx];
            if n > 0 {
                *counts.entry((method, path.to_string(), code)).or_insert(0) += n;
            }
        }
        for &(code, n) in &self.extra {
            *counts.entry((method, path.to_string(), code)).or_insert(0) += n;
        }
    }
}

#[derive(Debug, Default)]
struct ShardStats {
    by_method: [HashMap<String, RouteStats>; 8],
}

/// Inputs that come from application state at scrape time.
#[derive(Debug, Default)]
pub struct Snapshot {
    /// `(layer name, frame count)` for every dict layer, sorted by name.
    pub tile_timestamps: Vec<(String, usize)>,
    /// Age of the newest radar frame in seconds, when known.
    pub mrms_age_s: Option<i64>,
    /// Lines from `radar_core::nowcast_skill::prometheus_lines`.
    pub skill_lines: Vec<String>,
}

impl Metrics {
    /// Record one finished request. Called after the handler, so a scrape never counts itself.
    pub fn record(&self, method: &str, route: &str, status: u16, elapsed_secs: f64) {
        let method_idx = method_index(method);
        let shard_idx = TLS_SHARD.with(|i| *i);
        let mut shard = self.shards[shard_idx]
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let map = &mut shard.by_method[method_idx];
        if let Some(stats) = map.get_mut(route) {
            stats.bump(status, elapsed_secs);
        } else {
            let mut stats = RouteStats::default();
            stats.bump(status, elapsed_secs);
            map.insert(route.to_string(), stats);
        }
    }

    /// The exact `/api/metrics` body: `"\n".join(lines) + "\n"`.
    #[must_use]
    pub fn render(&self, snap: &Snapshot) -> String {
        let mut lines: Vec<String> = Vec::new();
        for (name, value) in self.counters.named() {
            lines.push(format!("# TYPE radar_ng_{name} counter"));
            lines.push(format!("radar_ng_{name} {value}"));
        }
        lines.push("# TYPE radar_ng_tile_timestamps gauge".into());
        for (layer, count) in &snap.tile_timestamps {
            lines.push(format!(
                "radar_ng_tile_timestamps{{layer=\"{layer}\"}} {count}"
            ));
        }
        if let Some(age) = snap.mrms_age_s {
            lines.push("# TYPE radar_ng_mrms_age_seconds gauge".into());
            lines.push(format!("radar_ng_mrms_age_seconds {age}"));
        }
        lines.extend(snap.skill_lines.iter().cloned());

        let mut counts: BTreeMap<(&'static str, String, u16), u64> = BTreeMap::new();
        let mut durations: BTreeMap<(&'static str, String), f64> = BTreeMap::new();
        for shard_lock in &self.shards {
            let shard = shard_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (method_idx, map) in shard.by_method.iter().enumerate() {
                let method = METHODS[method_idx];
                for (path, stats) in map {
                    stats.push_counts(method, path, &mut counts);
                    *durations.entry((method, path.clone())).or_insert(0.0) += stats.duration_secs;
                }
            }
        }
        lines.push("# TYPE radar_ng_http_requests_total counter".into());
        for ((method, path, status), count) in &counts {
            lines.push(format!(
                "radar_ng_http_requests_total{{method=\"{method}\",path=\"{path}\",status=\"{status}\"}} {count}"
            ));
        }
        lines.push("# TYPE radar_ng_http_request_duration_seconds_sum counter".into());
        for ((method, path), duration) in &durations {
            lines.push(format!(
                "radar_ng_http_request_duration_seconds_sum{{method=\"{method}\",path=\"{path}\"}} {duration:.6}"
            ));
        }
        let mut body = lines.join("\n");
        body.push('\n');
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_block_order_and_format() {
        let m = Metrics::default();
        m.counters
            .rate_limited_requests_total
            .fetch_add(2, Ordering::Relaxed);
        let text = m.render(&Snapshot::default());
        assert!(text.starts_with(
            "# TYPE radar_ng_forecast_requests_total counter\nradar_ng_forecast_requests_total 0\n"
        ));
        assert!(text.contains("radar_ng_rate_limited_requests_total 2\n"));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn http_lines_are_sorted_and_durations_use_six_decimals() {
        let m = Metrics::default();
        m.record("GET", "/api/livez", 200, 0.0012);
        m.record("GET", "/api/livez", 200, 0.0003);
        m.record("GET", "unmatched", 404, 0.5);
        let text = m.render(&Snapshot::default());
        let a = text
            .find("path=\"/api/livez\",status=\"200\"} 2")
            .expect("count line");
        let b = text
            .find("path=\"unmatched\",status=\"404\"} 1")
            .expect("count line");
        assert!(a < b);
        assert!(text.contains("radar_ng_http_request_duration_seconds_sum{method=\"GET\",path=\"/api/livez\"} 0.001500\n"));
    }

    #[test]
    fn tile_gauge_and_age_lines() {
        let m = Metrics::default();
        let snap = Snapshot {
            tile_timestamps: vec![("radar".into(), 3)],
            mrms_age_s: Some(42),
            skill_lines: vec!["radar_ng_nowcast_skill_runs 8".into()],
        };
        let text = m.render(&snap);
        assert!(text.contains("radar_ng_tile_timestamps{layer=\"radar\"} 3\n"));
        assert!(text.contains("radar_ng_mrms_age_seconds 42\n"));
        assert!(text.contains("radar_ng_nowcast_skill_runs 8\n"));
    }

    #[test]
    fn unknown_http_methods_collapse_to_other() {
        let m = Metrics::default();
        m.record("M00001", "unmatched", 405, 0.01);
        m.record("M00002", "unmatched", 405, 0.02);
        let text = m.render(&Snapshot::default());
        assert!(text.contains(
            "radar_ng_http_requests_total{method=\"OTHER\",path=\"unmatched\",status=\"405\"} 2\n"
        ));
        assert!(!text.contains("M00001"));
        assert!(!text.contains("M00002"));
    }
}
