//! Level II pool activities: the housekeeping tick and one bounded station poll.

use std::sync::Arc;
use std::time::Duration;

use radar_level2::poller::{Poller, enabled};
use radar_types::payloads::level2::{Level2PollInput, Level2PollResult, Level2Tick};
use temporalio_macros::activities;
use temporalio_sdk::activities::{ActivityContext, ActivityError};

use crate::support::{unit_heartbeat, with_cancel};

/// Heartbeat period for `level2_poll_station`, well inside `LEVEL2_POLL_STATION.heartbeat_s` (30 s).
const POLL_HEARTBEAT_EVERY: Duration = Duration::from_secs(10);

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Activity implementer for the `level2` pool. Built only when the numeric gate is on.
pub struct Level2Activities {
    poller: Option<Poller>,
}

impl Level2Activities {
    /// With the gate off the pool still polls its queue, and every tick reports `enabled: false`.
    pub fn from_env() -> anyhow::Result<Self> {
        let poller = if enabled()? {
            Some(Poller::from_env()?)
        } else {
            None
        };
        Ok(Self { poller })
    }
}

#[activities]
impl Level2Activities {
    /// `level2_tick`: reap, evict and list demanded stations. Cancellation drops it at the next await.
    #[activity(name = "level2_tick")]
    pub async fn tick(self: Arc<Self>, ctx: ActivityContext) -> Result<Level2Tick, ActivityError> {
        let Some(poller) = &self.poller else {
            return Ok(Level2Tick::default());
        };
        let tick = with_cancel(&ctx, poller.tick()).await?;
        Ok(Level2Tick {
            stations: tick.stations,
            enabled: true,
        })
    }

    /// `level2_poll_station`: one poll. A fallback is a result, not a failure.
    #[activity(name = "level2_poll_station")]
    pub async fn poll_station(
        self: Arc<Self>,
        ctx: ActivityContext,
        input: Level2PollInput,
    ) -> Result<Level2PollResult, ActivityError> {
        let Some(poller) = &self.poller else {
            return Ok(Level2PollResult {
                status: "skipped".into(),
                reason: Some("gate_disabled".into()),
            });
        };
        let beat = unit_heartbeat(&ctx);
        let _heartbeat = AbortOnDrop(tokio::spawn(async move {
            let mut ticker = tokio::time::interval(POLL_HEARTBEAT_EVERY);
            loop {
                ticker.tick().await;
                beat();
            }
        }));
        let outcome = with_cancel(&ctx, poller.poll(&input.station)).await?;
        Ok(Level2PollResult {
            status: outcome.status.into(),
            reason: outcome.reason,
        })
    }
}
