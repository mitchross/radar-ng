//! Fixed-schema OTLP/HTTP spans. Only sampled RadarNG requests enter the bounded export queue.
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use radar_core::traces::{Exporter, Kind, span, span_id};
use serde_json::json;

#[derive(Clone)]
pub(crate) struct Context {
    pub trace_id: String,
    span_id: String,
    tx: Exporter,
}

fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

impl Context {
    pub(crate) fn parse(tx: Option<&Exporter>, header: &str) -> Option<Self> {
        let tx = tx?;
        let parts = header
            .strip_prefix("00-")?
            .strip_suffix("-01")?
            .split_once('-')?;
        let valid = |s: &str, n| {
            s.len() == n
                && s.bytes().all(|b| matches!(b, b'0'..=b'9'|b'a'..=b'f'))
                && s.bytes().any(|b| b != b'0')
        };
        if !valid(parts.0, 32) || !valid(parts.1, 16) {
            return None;
        }
        Some(Self {
            trace_id: parts.0.into(),
            span_id: parts.1.into(),
            tx: tx.clone(),
        })
    }

    pub(crate) fn client(
        &self,
        platform: &str,
        operation: &str,
        outcome: &str,
        started: u64,
        ms: u32,
    ) {
        let start = Duration::from_millis(started);
        let elapsed = Duration::from_millis(ms.into());
        if (start + elapsed).abs_diff(now()) > Duration::from_secs(300) {
            return;
        }
        let service = if platform == "web" {
            "radar-ng-web"
        } else {
            "radar-ng-mobile"
        };
        let mut span = span(
            &self.trace_id,
            &self.span_id,
            operation,
            Kind::Client,
            start,
            start + elapsed,
            outcome == "error",
        );
        span["attributes"] = json!([
            {"key":"platform","value":{"stringValue":platform}},
            {"key":"outcome","value":{"stringValue":outcome}}
        ]);
        let _ = self.tx.try_send((service, span));
    }

    async fn child<T>(
        &self,
        name: &str,
        kind: Kind,
        work: impl Future<Output = T>,
        result: impl FnOnce(&T) -> (bool, Option<u16>),
    ) -> T {
        let child = Self {
            span_id: span_id(),
            ..self.clone()
        };
        let start = now();
        let timer = Instant::now();
        let output = CURRENT.scope(child.clone(), work).await;
        let elapsed = timer.elapsed();
        let (error, status) = result(&output);
        let mut span = span(
            &child.trace_id,
            &child.span_id,
            name,
            kind,
            start,
            start + elapsed,
            error,
        );
        span["parentSpanId"] = json!(self.span_id);
        if let Some(code) = status {
            span["attributes"] =
                json!([{"key":"http.response.status_code","value":{"intValue":code.to_string()}}]);
        }
        let _ = self.tx.try_send(("radar-ng-api", span));
        output
    }

    pub(crate) async fn server(
        &self,
        route: &str,
        work: impl Future<Output = axum::response::Response>,
    ) -> axum::response::Response {
        self.child(route, Kind::Server, work, |res| {
            (res.status().is_server_error(), Some(res.status().as_u16()))
        })
        .await
    }
}

tokio::task_local! { static CURRENT: Context; }

pub(crate) async fn remote<T>(
    name: &'static str,
    work: impl Future<Output = T>,
    failed: impl FnOnce(&T) -> bool,
) -> T {
    if let Ok(parent) = CURRENT.try_with(Clone::clone) {
        parent
            .child(name, Kind::Client, work, |value| (failed(value), None))
            .await
    } else {
        work.await
    }
}

pub(crate) async fn dependency<T>(
    name: &'static str,
    work: impl Future<Output = T>,
    failed: impl FnOnce(&T) -> bool,
) -> T {
    if let Ok(parent) = CURRENT.try_with(Clone::clone) {
        parent
            .child(name, Kind::Internal, work, |value| (failed(value), None))
            .await
    } else {
        work.await
    }
}

pub(crate) async fn http(
    name: &'static str,
    work: impl Future<Output = Result<crate::upstream::Fetched, crate::upstream::UpstreamError>>,
) -> Result<crate::upstream::Fetched, crate::upstream::UpstreamError> {
    if let Ok(parent) = CURRENT.try_with(Clone::clone) {
        parent
            .child(name, Kind::Client, work, |result| match result {
                Ok(response) => (!response.is_success(), Some(response.status.as_u16())),
                Err(_) => (true, None),
            })
            .await
    } else {
        work.await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsampled_zero_and_malformed_context_and_stale_reports() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let valid = "00-00112233445566778899aabbccddeeff-0123456789abcdef-01";
        for invalid in [
            format!("{}-00", &valid[..valid.len() - 3]),
            valid.replace("00112233445566778899aabbccddeeff", &"0".repeat(32)),
            valid.replace("0123456789abcdef", &"0".repeat(16)),
            valid.to_uppercase(),
            format!("{valid}-01"),
            valid.replace('1', "x"),
        ] {
            assert!(Context::parse(Some(&tx), &invalid).is_none());
        }
        assert!(Context::parse(None, valid).is_none());
        let ctx = Context::parse(Some(&tx), valid).unwrap();
        for timestamp in [0, u64::MAX] {
            ctx.client("web", "forecast", "ok", timestamp, 10);
        }
        assert!(rx.try_recv().is_err());
    }
}
