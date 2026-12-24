//! Auxiliary ingest activities: lightning stream, tropical feed, tile cleanup (spec sections 4.5, 4.6, 4.8).

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use radar_alerts::lightning::{LightningConfig, LightningError, lightning_consume_stream};
use radar_aux::sky::{SkyConfig, SkyError, sky_fetch_and_publish};
use radar_aux::static_data::{StaticDataConfig, StaticDataError, ensure_static_data};
use radar_aux::tile_cleanup::{TileCleanupConfig, tile_cleanup_sweep};
use radar_aux::tropical::{TropicalConfig, tropical_fetch_and_publish};
use radar_types::payloads::cleanup::TileCleanupResult;
use radar_types::payloads::lightning::LightningRunResult;
use radar_types::payloads::sky::SkyResult;
use radar_types::payloads::static_data::StaticDataResult;
use radar_types::payloads::tropical::TropicalResult;
use temporalio_macros::activities;
use temporalio_sdk::activities::{ActivityContext, ActivityError};
use tokio_util::sync::CancellationToken;

use crate::support::{json_heartbeat, non_retryable, with_cancel};

/// Time a stream run needs after its last second to flush and report back.
const STREAM_FINISH_MARGIN: Duration = Duration::from_secs(45);

/// The requested duration, cut to what is left before `deadline`. A retry shares the first attempt's
/// schedule-to-close deadline, so asking for the full hour again could never finish.
fn stream_duration(requested: Duration, deadline: Option<SystemTime>, now: SystemTime) -> Duration {
    deadline.map_or(requested, |deadline| {
        let left = deadline.duration_since(now).unwrap_or_default();
        requested.min(left.saturating_sub(STREAM_FINISH_MARGIN))
    })
}

/// Activity implementer for lightning, tropical, sky, static data and tile-cleanup (`aux` role, and
/// `legacy`/`all`).
pub struct AuxActivities {
    http: reqwest::Client,
    tropical: TropicalConfig,
    sky: SkyConfig,
    static_data: StaticDataConfig,
}

impl AuxActivities {
    /// Build from the shared HTTP client and the tropical, sky and static-data configuration.
    pub fn new(
        http: reqwest::Client,
        tropical: TropicalConfig,
        sky: SkyConfig,
        static_data: StaticDataConfig,
    ) -> Self {
        Self {
            http,
            tropical,
            sky,
            static_data,
        }
    }
}

#[activities]
impl AuxActivities {
    /// `lightning_consume_stream`: run the strike stream for `duration_s` seconds. Cancellation stops the
    /// stream at its next await point. Heartbeats carry the stream counters every 30 s.
    #[activity(name = "lightning_consume_stream")]
    pub async fn consume_stream(
        self: Arc<Self>,
        ctx: ActivityContext,
        duration_s: i64,
    ) -> Result<LightningRunResult, ActivityError> {
        let config = LightningConfig::from_env()?;
        let duration = stream_duration(
            Duration::from_secs(u64::try_from(duration_s).unwrap_or(0)),
            ctx.info().deadline,
            SystemTime::now(),
        );
        let token = CancellationToken::new();
        let finished = CancellationToken::new();
        let (bridge, watcher, done) = (token.clone(), ctx.clone(), finished.clone());
        tokio::spawn(async move {
            tokio::select! {
                () = watcher.cancelled() => bridge.cancel(),
                () = done.cancelled() => {}
            }
        });
        let beat = json_heartbeat(&ctx);
        let outcome =
            lightning_consume_stream(config, duration, token, move |details| beat(details)).await;
        finished.cancel();
        match outcome {
            Ok(result) => Ok(result),
            Err(LightningError::Cancelled) => Err(ActivityError::cancelled()),
            Err(LightningError::Other(err)) => Err(err.into()),
        }
    }

    /// `tropical_fetch_and_publish`: fetch the storm feed and publish its GeoJSON.
    ///
    /// TODO(integration): `radar_aux::tropical::fetch_gis` builds its job closure with an elided `&str`
    /// tuple element, so its future is not `Send` for every lifetime and the activity macro rejects this
    /// method. Fix the closure annotation in radar-aux, then drop the blocking-thread hop here. Until then the
    /// future runs to completion on a blocking thread. Cancelling the activity stops waiting on it, but the
    /// thread finishes on its own, bounded by the feed and GIS HTTP timeouts.
    #[activity(name = "tropical_fetch_and_publish")]
    pub async fn fetch_and_publish(
        self: Arc<Self>,
        ctx: ActivityContext,
    ) -> Result<TropicalResult, ActivityError> {
        let this = Arc::clone(&self);
        let run = tokio::task::spawn_blocking(move || {
            tokio::runtime::Handle::current()
                .block_on(tropical_fetch_and_publish(&this.tropical, &this.http))
        });
        let work = async move {
            let joined = run
                .await
                .map_err(|err| anyhow::anyhow!("tropical task failed: {err}"))?;
            joined.map_err(anyhow::Error::from)
        };
        with_cancel(&ctx, work).await
    }

    /// `sky_fetch_and_publish`: one sky product, at most one upstream request. Upstream failures are
    /// reported in the result; local failures are non-retryable, so nothing re-requests in this slot.
    #[activity(name = "sky_fetch_and_publish")]
    pub async fn sky_fetch_and_publish(
        self: Arc<Self>,
        ctx: ActivityContext,
        product: String,
    ) -> Result<SkyResult, ActivityError> {
        let work = async move {
            sky_fetch_and_publish(&self.sky, &product)
                .await
                .map_err(|err: SkyError| non_retryable(err.to_string()))
        };
        with_cancel(&ctx, work).await
    }

    /// `static_data_ensure`: build one static-data product unless its marker exists. Heartbeats carry
    /// the conversion progress. An unknown product is non-retryable; download errors retry.
    #[activity(name = "static_data_ensure")]
    pub async fn static_data_ensure(
        self: Arc<Self>,
        ctx: ActivityContext,
        product: String,
    ) -> Result<StaticDataResult, ActivityError> {
        let beat = json_heartbeat(&ctx);
        let work = async move {
            ensure_static_data(&self.static_data, &self.http, &product, beat)
                .await
                .map_err(|err| match err {
                    StaticDataError::UnknownProduct(_) => non_retryable(err.to_string()),
                    other => anyhow::anyhow!(other).into(),
                })
        };
        with_cancel(&ctx, work).await
    }

    /// `tile_cleanup_sweep`: sweep expired tiles and grids across all layers.
    #[activity(name = "tile_cleanup_sweep")]
    pub async fn tile_cleanup(
        self: Arc<Self>,
        ctx: ActivityContext,
    ) -> Result<TileCleanupResult, ActivityError> {
        let config = TileCleanupConfig::from_env()?;
        with_cancel(&ctx, tile_cleanup_sweep(&config)).await
    }
}

#[cfg(test)]
mod tests {
    use radar_types::payloads::lightning::RUN_DURATION_S;
    use radar_types::retry::LIGHTNING_CONSUME_STREAM;

    use super::*;

    #[test]
    fn a_retry_streams_only_until_the_shared_deadline() {
        let scheduled = SystemTime::UNIX_EPOCH;
        let after = |s: u64| scheduled + Duration::from_secs(s);
        let requested = Duration::from_secs(RUN_DURATION_S.unsigned_abs());
        let schedule_to_close = LIGHTNING_CONSUME_STREAM.schedule_to_close_s.expect("set");

        // First attempt: start-to-close is the nearer deadline, and the full hour fits.
        let first = Some(after(LIGHTNING_CONSUME_STREAM.start_to_close_s));
        assert_eq!(stream_duration(requested, first, scheduled), requested);

        // Retry 22 minutes in: it ends before schedule-to-close instead of running past it.
        let shared = Some(after(schedule_to_close));
        let retry = stream_duration(requested, shared, after(1349));
        assert_eq!(retry, Duration::from_secs(schedule_to_close - 1349 - 45));

        assert_eq!(stream_duration(requested, None, scheduled), requested);
        assert_eq!(
            stream_duration(requested, shared, after(schedule_to_close + 1)),
            Duration::ZERO
        );
    }
}
