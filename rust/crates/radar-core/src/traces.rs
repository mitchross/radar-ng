//! Bounded, best-effort OTLP/HTTP trace export shared by the API and workers.
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;

/// OTLP JSON encodes span kinds as their protobuf number.
pub enum Kind {
    Internal = 1,
    Server = 2,
    Client = 3,
    Consumer = 5,
}

/// The variant bit in the second half of a v4 UUID guarantees a nonzero span ID.
pub fn span_id() -> String {
    hex::encode(&Uuid::new_v4().as_bytes()[8..])
}

/// Build an OTLP span from a bounded operation name and Unix timestamps.
pub fn span(
    trace_id: &str,
    id: &str,
    name: &str,
    kind: Kind,
    start: Duration,
    end: Duration,
    failed: bool,
) -> Value {
    json!({
        "traceId": trace_id, "spanId": id, "name": name, "kind": kind as u8,
        "startTimeUnixNano": start.as_nanos().to_string(),
        "endTimeUnixNano": end.as_nanos().to_string(),
        "status": {"code": if failed { 2 } else { 0 }}
    })
}

/// Queue of service names and OTLP JSON spans. Use `try_send` to avoid blocking a request.
pub type Exporter = mpsc::Sender<(&'static str, Value)>;

/// Send batches only when a collector is configured and a Tokio runtime is available.
pub fn exporter(base: &str, http: &reqwest::Client) -> Option<Exporter> {
    if base.is_empty() {
        return None;
    }
    let runtime = tokio::runtime::Handle::try_current().ok()?;
    let endpoint = format!("{}/v1/traces", base.trim_end_matches('/'));
    let http = http.clone();
    let (tx, mut rx) = mpsc::channel(1024);
    runtime.spawn(async move {
        let mut batch = Vec::with_capacity(128);
        while let Some(first) = rx.recv().await {
            batch.push(first);
            tokio::time::sleep(Duration::from_millis(100)).await;
            while batch.len() < 128 {
                let Ok(next) = rx.try_recv() else { break };
                batch.push(next);
            }
            let mut services = std::collections::BTreeMap::<_, Vec<Value>>::new();
            for (service, span) in batch.drain(..) {
                services.entry(service).or_default().push(span);
            }
            let resources: Vec<_> = services.into_iter().map(|(name, spans)| json!({
                "resource":{"attributes":[{"key":"service.name","value":{"stringValue":name}}]},
                "scopeSpans":[{"scope":{"name":"radar-ng"},"spans":spans}]
            })).collect();
            let result = http
                .post(&endpoint)
                .timeout(Duration::from_secs(5))
                .json(&json!({"resourceSpans":resources}))
                .send()
                .await;
            if !result.is_ok_and(|r| r.status().is_success()) {
                tracing::warn!("trace batch export failed");
            }
        }
    });
    Some(tx)
}
