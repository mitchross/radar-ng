//! radar-api: the single-process replacement for the radar-ng tile-server pod.
//!
//! One axum server does the work of three processes: the Caddy front proxy (static lanes, the
//! error override, `X-Client-IP`, the access log), the FastAPI application (every `/api` and `/v1`
//! route), and the go-pmtiles sidecar (basemap vector tiles, read here straight from the archive).
//! Routes, parameters, JSON bodies, status codes and headers match the old service, so the apps
//! do not change. Deliberate differences are listed in the crate README.
//!
//! Public surface: [`router`] builds the application, [`serve`] runs it, and [`AppState::from_env`]
//! reads the process configuration.

mod alerts;
mod archive;
mod basemap;
mod briefing;
mod client_ip;
mod climate;
mod config;
mod edge;
mod files;
mod forecast;
mod grid;
mod health;
mod imagery_cache;
mod isobars;
mod level2;
mod manifest;
mod marine;
mod metrics;
mod normals;
mod north_america_radar;
mod nowcast;
mod outlooks;
mod palettes;
mod params;
mod places;
mod prefetch;
mod rainviewer;
mod ratelimit;
mod replays;
mod respond;
mod satellite;
mod sky;
mod snow;
mod spc;
mod state;
mod telemetry;
mod tides;
mod tornado_history;
mod traces;
mod upstream;
mod web;
mod wind;
mod workflows;

use std::net::SocketAddr;

use anyhow::{Context, Result};
use axum::Router;
use axum::http::{HeaderMap, StatusCode, Version, header};
use axum::middleware::{from_fn, from_fn_with_state};
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{Predicate, SizeAbove};

pub use config::Config;
pub use state::AppState;

/// True for the JSON and text bodies the API produces. Tiles, imagery and vector tiles are binary
/// or already compressed, so they are never compressed again.
fn is_json_or_text(
    _: StatusCode,
    _: Version,
    headers: &HeaderMap,
    _: &axum::http::Extensions,
) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            let ct = ct.to_ascii_lowercase();
            ct.starts_with("application/json")
                || ct.starts_with("application/geo+json")
                || ct.starts_with("text/")
        })
}

/// The whole application: the `/api` routes, the `/v1` routes (unless `DISABLE_WORKFLOW_ROUTES=1`),
/// the static lanes, the web radar on the fallback (when `WEB_ROOT` is set), and the global
/// middleware. Only the API routes are compressed (gzip or br, from `Accept-Encoding`); the static
/// lanes serve their bytes as stored.
pub fn router(state: AppState) -> Router {
    let mut api = edge::api_router();
    if state.config.workflow_routes_enabled {
        api = api.merge(workflows::routes());
    }
    let level2 = level2::routes();
    let telemetry = telemetry::routes();
    let api =
        api.layer(CompressionLayer::new().compress_when(SizeAbove::new(1024).and(is_json_or_text)));
    let statics = basemap::static_router(
        state.config.tile_dir.clone(),
        state.config.basemap_root.clone(),
        state.tiles.clone(),
    )
    .layer(from_fn(basemap::static_error_override));
    Router::new()
        .merge(api)
        .merge(level2)
        .merge(telemetry)
        .merge(rainviewer::tile_router())
        .merge(statics)
        .fallback(edge::unmatched)
        .layer(from_fn_with_state(state.clone(), edge::edge))
        .with_state(state)
}

/// Bind `config.listen_addr` and serve until Ctrl-C or SIGTERM.
///
/// # Errors
/// Fails when logging cannot start, the state cannot be built, or the listener cannot bind.
pub async fn serve(config: Config) -> Result<()> {
    radar_core::logging::init("radar-api")?;
    let addr: SocketAddr = config.listen_addr;
    let state = AppState::new(config)?;
    attach_level2(&state);
    let app = router(state).into_make_service_with_connect_info::<SocketAddr>();
    use axum::serve::ListenerExt;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?
        .tap_io(|stream| {
            let _ = stream.set_nodelay(true);
        });
    tracing::info!("radar-api listening on {addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("serving HTTP")?;
    Ok(())
}

/// Connects the Level II viewport service in the background when its gate is on, so the listener
/// binds at once and MRMS keeps serving. An unreachable database (cold start) is retried with capped
/// backoff; Level II routes 404 until it attaches. Config errors leave it off (MRMS only).
fn attach_level2(state: &AppState) {
    match radar_level2::runtime::enabled() {
        Ok(true) => {
            let state = state.clone();
            tokio::spawn(async move {
                let svc = radar_level2::retry::retry(
                    radar_level2::retry::Backoff::STARTUP,
                    radar_level2::runtime::service,
                    radar_level2::leases::is_transient,
                    |attempt, e, wait| {
                        tracing::warn!(
                            attempt,
                            ?wait,
                            "Level II viewport not ready, retrying: {e:#}"
                        );
                    },
                )
                .await;
                match svc {
                    Ok(svc) => {
                        state.set_level2(svc);
                        tracing::info!("Level II viewport attached");
                    }
                    Err(e) => tracing::error!("Level II viewport disabled: {e:#}"),
                }
            });
        }
        Ok(false) => {}
        Err(e) => tracing::error!("Level II viewport gate invalid: {e}"),
    }
}

/// Resolves on Ctrl-C, or on SIGTERM where the platform has it.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
