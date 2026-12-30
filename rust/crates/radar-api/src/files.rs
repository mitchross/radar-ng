//! Passthrough JSON files written by the workers: `/api/lightning`, `/api/storms`, `/api/tropical`
//! (spec 5.7, 5.8, 5.10).
//!
//! Each file is read on the blocking pool and returned as parsed. A missing file answers a
//! `no_data` body and an unreadable or malformed file answers a `state_read_failed` body, both
//! with `200`. Only the lightning `no_data` body carries `generated_at`.

use std::path::Path;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::respond;
use crate::state::AppState;

/// The outcome of reading one worker file.
enum Read {
    /// The file validated as JSON and retains its raw encoded bytes.
    Value(Bytes),
    /// The file does not exist.
    Missing,
    /// The file could not be read or parsed.
    Failed,
}

fn read_file(path: &Path, key: &str) -> Read {
    match radar_core::state_pg::read_doc_or_disk(path, Some(key)) {
        Ok(Some(bytes)) => match serde_json::from_slice::<serde::de::IgnoredAny>(&bytes) {
            Ok(_) => Read::Value(Bytes::from(bytes)),
            Err(_) => Read::Failed,
        },
        Ok(None) => Read::Missing,
        Err(_) => Read::Failed,
    }
}

/// The shared passthrough. `missing` is the body for an absent file and `cache_max_age` the CC value.
async fn passthrough(
    state: &AppState,
    file: &'static str,
    missing: Value,
    cache_max_age: u64,
) -> Response {
    if let Some((fetched_at, cached)) = state.worker_files.get(&file)
        && fetched_at.elapsed() < Duration::from_secs(cache_max_age)
    {
        return respond::json_bytes(
            StatusCode::OK,
            cached,
            Some(&respond::public_max_age(cache_max_age)),
        )
        .into_response();
    }
    let path = state.state_file(file);
    let outcome = crate::traces::dependency(
        "Read worker output",
        tokio::task::spawn_blocking(move || read_file(&path, file)),
        |r| !matches!(r, Ok(Read::Value(_))),
    )
    .await
    .unwrap_or(Read::Failed);
    let cc = respond::public_max_age(cache_max_age);
    match outcome {
        Read::Value(bytes) => {
            state
                .worker_files
                .insert(file, (Instant::now(), bytes.clone()));
            respond::json_bytes(StatusCode::OK, bytes, Some(&cc)).into_response()
        }
        Read::Missing => respond::json(StatusCode::OK, &missing, Some(&cc)).into_response(),
        Read::Failed => respond::json(
            StatusCode::OK,
            &json!({
                "type": "FeatureCollection",
                "features": [],
                "reason": "state_read_failed",
            }),
            Some(&cc),
        )
        .into_response(),
    }
}

/// `GET /api/lightning` (CC 10).
pub async fn get_lightning(State(state): State<AppState>) -> Response {
    let missing = json!({ "type": "FeatureCollection", "features": [], "generated_at": 0, "reason": "no_data" });
    passthrough(&state, "lightning.json", missing, 10).await
}

/// `GET /api/storms` (CC 30).
pub async fn get_storms(State(state): State<AppState>) -> Response {
    let missing = json!({ "type": "FeatureCollection", "features": [], "reason": "no_data" });
    passthrough(&state, "storms.json", missing, 30).await
}

/// `GET /api/tropical` (CC 180).
pub async fn get_tropical(State(state): State<AppState>) -> Response {
    let missing = json!({ "type": "FeatureCollection", "features": [], "reason": "no_data" });
    passthrough(&state, "tropical.json", missing, 180).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_malformed_and_valid_files() {
        let tmp = tempfile::tempdir().expect("tmp");
        assert!(matches!(
            read_file(&tmp.path().join("nope.json"), "nope.json"),
            Read::Missing
        ));
        std::fs::write(tmp.path().join("bad.json"), "{").expect("write");
        assert!(matches!(
            read_file(&tmp.path().join("bad.json"), "bad.json"),
            Read::Failed
        ));
        std::fs::write(tmp.path().join("ok.json"), "[1,2]").expect("write");
        match read_file(&tmp.path().join("ok.json"), "ok.json") {
            Read::Value(b) => {
                let v: Value = serde_json::from_slice(&b).unwrap();
                assert_eq!(v, json!([1, 2]));
            }
            _ => panic!("expected a value"),
        }
    }
}
