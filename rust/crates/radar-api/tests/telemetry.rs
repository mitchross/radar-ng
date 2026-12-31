//! HTTP tests for the `/api/telemetry/v1/*` relay against a local mock collector.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::routing::post;
use http_body_util::BodyExt;
use radar_api::{AppState, Config, router};
use tempfile::TempDir;
use tower::ServiceExt;

type Seen = Arc<Mutex<Vec<(String, HeaderMap, Bytes)>>>;

fn app(dir: &TempDir, tweak: impl FnOnce(&mut Config)) -> Router {
    let root = dir.path();
    let mut cfg = Config::defaults_for(root.join("state"), root.join("grid"), root.join("tiles"));
    cfg.rate_limit_rps = 100_000.0;
    cfg.rate_limit_burst = 100_000.0;
    cfg.telemetry_rate_per_min = 6_000_000.0;
    cfg.telemetry_rate_burst = 100_000.0;
    tweak(&mut cfg);
    router(AppState::new(cfg).expect("state"))
}

/// A mock collector that records each request and answers 200 `{}`.
async fn collector(status: StatusCode) -> (String, Seen) {
    let seen: Seen = Arc::default();
    let record = |path: &'static str, seen: Seen| {
        move |headers: HeaderMap, body: Bytes| async move {
            seen.lock().unwrap().push((path.to_string(), headers, body));
            (status, [(header::CONTENT_TYPE, "application/json")], "{}")
        }
    };
    let mock = Router::new()
        .route("/v1/traces", post(record("/v1/traces", seen.clone())))
        .route("/v1/logs", post(record("/v1/logs", seen.clone())));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock).await;
    });
    (format!("http://{addr}"), seen)
}

fn otlp(path: &str, auth: Option<&str>, body: impl Into<Body>) -> Request<Body> {
    let mut b = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-protobuf");
    if let Some(a) = auth {
        b = b.header(header::AUTHORIZATION, a);
    }
    b.body(body.into()).expect("request")
}

async fn status(app: &Router, req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let resp = app.clone().oneshot(req).await.expect("infallible");
    let code = resp.status();
    let body = resp.into_body().collect().await.expect("body").to_bytes();
    (code, body.to_vec())
}

#[tokio::test]
async fn disabled_without_upstream_is_404() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir, |_| {});
    let (code, _) = status(&app, otlp("/api/telemetry/v1/traces", None, "x")).await;
    assert_eq!(code, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn missing_or_wrong_token_is_401_and_never_forwarded() {
    let (base, seen) = collector(StatusCode::OK).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir, |c| {
        c.otlp_upstream = base;
        c.telemetry_token = "s3cret".into();
    });
    for auth in [None, Some("Bearer nope"), Some("s3cret")] {
        let (code, _) = status(&app, otlp("/api/telemetry/v1/logs", auth, "x")).await;
        assert_eq!(code, StatusCode::UNAUTHORIZED, "{auth:?}");
    }
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn oversize_body_is_413() {
    let (base, seen) = collector(StatusCode::OK).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir, |c| c.otlp_upstream = base);
    let big = vec![0u8; 1024 * 1024 + 1];
    let (code, _) = status(&app, otlp("/api/telemetry/v1/traces", None, big.clone())).await;
    assert_eq!(code, StatusCode::PAYLOAD_TOO_LARGE);
    // A streamed body without Content-Length is cut off too.
    let stream = Body::from_stream(futures::stream::iter([Ok::<_, std::io::Error>(
        Bytes::from(big),
    )]));
    let (code, _) = status(&app, otlp("/api/telemetry/v1/traces", None, stream)).await;
    assert_eq!(code, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn non_otlp_content_type_is_415() {
    let (base, _) = collector(StatusCode::OK).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir, |c| c.otlp_upstream = base);
    let req = Request::builder()
        .method("POST")
        .uri("/api/telemetry/v1/traces")
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("x"))
        .unwrap();
    let (code, _) = status(&app, req).await;
    assert_eq!(code, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn forwards_body_and_headers_to_the_matching_signal() {
    let (base, seen) = collector(StatusCode::OK).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir, |c| {
        c.otlp_upstream = base;
        c.telemetry_token = "s3cret".into();
    });
    let mut req = otlp("/api/telemetry/v1/traces", Some("Bearer s3cret"), "spans");
    req.headers_mut()
        .insert(header::CONTENT_ENCODING, "gzip".parse().unwrap());
    let (code, body) = status(&app, req).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body, b"{}");
    let (code, _) = status(
        &app,
        otlp("/api/telemetry/v1/logs", Some("Bearer s3cret"), "records"),
    )
    .await;
    assert_eq!(code, StatusCode::OK);

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    let (path, headers, body) = &seen[0];
    assert_eq!(path, "/v1/traces");
    assert_eq!(body.as_ref(), b"spans");
    assert_eq!(headers[header::CONTENT_TYPE], "application/x-protobuf");
    assert_eq!(headers[header::CONTENT_ENCODING], "gzip");
    assert!(headers.get(header::AUTHORIZATION).is_none());
    assert_eq!(seen[1].0, "/v1/logs");
    assert_eq!(seen[1].2.as_ref(), b"records");
}

#[tokio::test]
async fn upstream_status_passes_through_and_transport_errors_are_502() {
    let (base, _) = collector(StatusCode::SERVICE_UNAVAILABLE).await;
    let dir = tempfile::tempdir().unwrap();
    let app1 = app(&dir, |c| c.otlp_upstream = base);
    let (code, _) = status(&app1, otlp("/api/telemetry/v1/logs", None, "x")).await;
    assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);

    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let app2 = app(&dir, |c| c.otlp_upstream = dead);
    let (code, _) = status(&app2, otlp("/api/telemetry/v1/logs", None, "x")).await;
    assert_eq!(code, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn upstream_redirects_are_not_followed() {
    let (target, seen) = collector(StatusCode::OK).await;
    let redirect = Router::new().fallback(move || {
        let to = format!("{target}/v1/traces");
        async move { (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, to)]) }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, redirect).await;
    });
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir, |c| c.otlp_upstream = base);
    let (code, _) = status(&app, otlp("/api/telemetry/v1/traces", None, "x")).await;
    assert_eq!(code, StatusCode::TEMPORARY_REDIRECT);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn stalled_upload_times_out_with_408() {
    let (base, seen) = collector(StatusCode::OK).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir, |c| c.otlp_upstream = base);
    let stalled = Body::from_stream(futures::stream::pending::<Result<Bytes, std::io::Error>>());
    let (code, _) = status(&app, otlp("/api/telemetry/v1/traces", None, stalled)).await;
    assert_eq!(code, StatusCode::REQUEST_TIMEOUT);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn per_client_limit_answers_429() {
    let (base, seen) = collector(StatusCode::OK).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir, |c| {
        c.otlp_upstream = base;
        c.telemetry_rate_per_min = 0.0;
        c.telemetry_rate_burst = 2.0;
    });
    let mut codes = Vec::new();
    for _ in 0..3 {
        codes.push(
            status(&app, otlp("/api/telemetry/v1/traces", None, "x"))
                .await
                .0,
        );
    }
    assert_eq!(
        codes,
        [
            StatusCode::OK,
            StatusCode::OK,
            StatusCode::TOO_MANY_REQUESTS
        ]
    );
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn get_is_405() {
    let (base, _) = collector(StatusCode::OK).await;
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir, |c| c.otlp_upstream = base);
    let req = Request::builder()
        .uri("/api/telemetry/v1/traces")
        .body(Body::empty())
        .unwrap();
    assert_eq!(status(&app, req).await.0, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn performance_accepts_only_bounded_timings_and_never_relays_them() {
    let dir = tempfile::tempdir().unwrap();
    let (base, seen) = collector(StatusCode::OK).await;
    let server = app(&dir, |c| {
        c.otlp_upstream = base;
        c.telemetry_token = "required".into();
    });
    let post_sample = |value: serde_json::Value| {
        Request::builder()
            .method("POST")
            .uri("/api/performance")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(value.to_string()))
            .unwrap()
    };
    let sample = serde_json::json!({"operation":"forecast","ms":140,"outcome":"ok"});
    let valid = serde_json::json!({"platform":"ios","samples":[
        sample,
        {"operation":"explain","ms":15,"outcome":"cancelled"},
        {"operation":"snow","ms":3100,"outcome":"ok"},
        {"operation":"briefing","ms":10000,"outcome":"error"}
    ]});
    assert_eq!(
        status(&server, post_sample(valid.clone())).await.0,
        StatusCode::NO_CONTENT
    );
    for platform in ["watchos", "carplay", "widget"] {
        let report = serde_json::json!({"platform":platform, "samples":[
            {"operation":"manifest","ms":87,"outcome":"ok"},
            {"operation":"tile","ms":121,"outcome":"error"}
        ]});
        assert_eq!(
            status(&server, post_sample(report)).await.0,
            StatusCode::NO_CONTENT
        );
    }
    let disabled = app(&dir, |_| {});
    assert_eq!(
        status(&disabled, post_sample(valid.clone())).await.0,
        StatusCode::NOT_FOUND
    );
    for bad in [
        serde_json::json!({"platform":"web","samples":[]}),
        serde_json::json!({"platform":"web","samples":vec![sample.clone(); 25]}),
        serde_json::json!({"platform":"web","samples":[{"operation":"forecast","ms":5,"outcome":"ok","url":"private"}]}),
        serde_json::json!({"platform":"web","samples":[{"operation":"private","ms":5,"outcome":"ok"}]}),
        serde_json::json!({"platform":"web","samples":[{"operation":"map","ms":900000,"outcome":"ok"}]}),
        serde_json::json!({"platform":"other","samples":[sample]}),
    ] {
        assert!(status(&server, post_sample(bad)).await.0.is_client_error());
    }
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn traced_request_links_client_route_cache_and_dependency_without_raw_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let (base, seen) = collector(StatusCode::OK).await;
    let server = app(&dir, |c| {
        c.open_meteo_base = format!("{base}/private-weather-url");
        c.otlp_upstream = base;
        c.telemetry_token = "required".into();
    });
    let id = "00112233445566778899aabbccddeeff";
    let parent = "0123456789abcdef";
    let header = format!("00-{id}-{parent}-01");
    let req = Request::builder()
        .uri("/api/forecast/42.1234/17.4567?source=private")
        .header("traceparent", &header)
        .body(Body::empty())
        .unwrap();
    // The mock has no forecast route. Its 404 makes the API return 502.
    assert_eq!(status(&server, req).await.0, StatusCode::BAD_GATEWAY);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let timing = serde_json::json!({"platform":"android","samples":[{"operation":"forecast","ms":250,
        "outcome":"error","started_ms":now-250,"traceparent":header}]});
    let report = Request::builder()
        .method("POST")
        .uri("/api/performance")
        .header(header::CONTENT_TYPE, "application/json")
        .header("traceparent", &header)
        .body(Body::from(timing.to_string()))
        .unwrap();
    assert_eq!(status(&server, report).await.0, StatusCode::NO_CONTENT);

    let spans = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let mut spans = std::collections::HashMap::new();
            for (path, _, bytes) in seen.lock().unwrap().iter() {
                assert_eq!(path, "/v1/traces");
                let payload = std::str::from_utf8(bytes).unwrap();
                for field in [
                    "private",
                    "42.1234",
                    "17.4567",
                    "required",
                    "/api/performance",
                ] {
                    assert!(!payload.contains(field));
                }
                let data: serde_json::Value = serde_json::from_slice(bytes).unwrap();
                for resource in data["resourceSpans"].as_array().unwrap() {
                    let service = &resource["resource"]["attributes"][0]["value"]["stringValue"];
                    for span in resource["scopeSpans"][0]["spans"].as_array().unwrap() {
                        let name = span["name"].as_str().unwrap();
                        assert_eq!(
                            service,
                            if name == "forecast" {
                                "radar-ng-mobile"
                            } else {
                                "radar-ng-api"
                            }
                        );
                        assert_eq!(span["traceId"], id);
                        assert_eq!(span["status"]["code"], 2);
                        spans.insert(name.to_string(), span.clone());
                    }
                }
            }
            if spans.len() >= 4 {
                break spans;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(spans.len(), 4);
    assert_eq!(spans["forecast"]["spanId"], parent);
    assert!(spans["forecast"].get("parentSpanId").is_none());
    for pair in [
        "forecast",
        "/api/forecast/{lat}/{lon}",
        "Forecast cache",
        "Open-Meteo forecast",
    ]
    .windows(2)
    {
        assert_eq!(spans[pair[1]]["parentSpanId"], spans[pair[0]]["spanId"]);
    }
}

#[tokio::test]
async fn trace_budget_limits_static_requests_and_skips_rate_limited_api_calls() {
    let dir = tempfile::tempdir().unwrap();
    let (base, seen) = collector(StatusCode::OK).await;
    let server = app(&dir, |c| {
        c.otlp_upstream = base;
        c.rate_limit_rps = 0.0;
        c.rate_limit_burst = 1.0;
    });
    let request = |uri: &str, trace: bool| {
        let mut request = Request::builder().uri(uri);
        if trace {
            request = request.header(
                "traceparent",
                "00-00112233445566778899aabbccddeeff-0123456789abcdef-01",
            );
        }
        request.body(Body::empty()).unwrap()
    };
    assert_eq!(
        status(&server, request("/api/palettes", false)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        status(&server, request("/api/palettes", true)).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    for _ in 0..2 {
        assert_eq!(
            status(&server, request("/tiles/missing.png", true)).await.0,
            StatusCode::NOT_FOUND
        );
    }
    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    let calls = seen.lock().unwrap();
    let body = calls
        .iter()
        .map(|(_, _, b)| std::str::from_utf8(b).unwrap())
        .collect::<String>();
    assert!(!body.contains("palettes"));
    assert!(!body.contains("missing.png"));
    assert!(body.contains("/tiles/{*path}"), "{body}");
    assert_eq!(body.matches("\"kind\":2").count(), 1, "{body}");
}
