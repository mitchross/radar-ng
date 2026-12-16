//! Temporal client adapters for the sibling crates' abstractions: the nowcast kicker and the WatchStorm
//! signaler. The sibling crates have no Temporal types, so the worker implements their traits here.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use async_trait::async_trait;
use futures::StreamExt;
use radar_alerts::alerts::{WatchCenter, WatchSignaler};
use radar_ingest::NowcastKicker;
use radar_types::payloads::watch_storm::WatchStormState;
use temporalio_client::envconfig::LoadClientConfigProfileOptions;
use temporalio_client::{
    Client, ClientOptions, Connection, WorkflowListOptions, WorkflowQueryOptions,
    WorkflowSignalOptions,
    schedules::{ScheduleOverlapPolicy, TriggerScheduleOptions},
};
use tokio::sync::Mutex;

use crate::workflows::watch_storm::WatchStormWorkflow;

/// Visibility query for running storm watches (spec 5.2).
pub const RUNNING_WATCHES_QUERY: &str =
    "WorkflowType='WatchStormWorkflow' AND ExecutionStatus='Running'";

/// Connect with the envconfig defaults: `TEMPORAL_ADDRESS` (default `localhost:7233`), `TEMPORAL_NAMESPACE`
/// (default `default`), and optional TLS and API-key variables. Plaintext when TLS is unset (spec 3.7).
pub async fn connect() -> anyhow::Result<Client> {
    let (connection_options, client_options) =
        ClientOptions::load_from_config(LoadClientConfigProfileOptions::default())
            .map_err(|err| anyhow::anyhow!("loading Temporal client configuration: {err}"))?;
    let connection = Connection::connect(connection_options)
        .await
        .context("connecting to Temporal")?;
    Client::new(connection, client_options).context("creating Temporal client")
}

/// Triggers the nowcast schedule with `BUFFER_ONE` overlap (spec 5.3). The caller enforces the timeout.
#[derive(Clone)]
pub struct ScheduleKicker {
    client: Client,
}

impl ScheduleKicker {
    /// Wrap a connected client.
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

#[async_trait]
impl NowcastKicker for ScheduleKicker {
    async fn trigger(
        &self,
        schedule_id: &str,
        timestamp: &str,
        _timeout: Duration,
    ) -> anyhow::Result<()> {
        tracing::debug!(schedule_id, timestamp, "triggering nowcast schedule");
        self.client
            .get_schedule_handle(schedule_id)
            .trigger(
                ScheduleOverlapPolicy::BufferOne,
                TriggerScheduleOptions::default(),
            )
            .await
            .context("triggering nowcast schedule")?;
        Ok(())
    }
}

const WATCH_LIST_TTL: Duration = Duration::from_secs(5);
const WATCH_CENTER_TTL: Duration = Duration::from_secs(15);

#[derive(Default)]
struct WatchSignalerCache {
    /// Running watches as `(workflow id, run id)`.
    watches: Option<(Instant, Vec<(String, String)>)>,
    /// Centers by workflow id, each tagged with the run it was read from.
    centers: HashMap<String, CachedCenter>,
}

struct CachedCenter {
    run_id: String,
    fetched_at: Instant,
    center: Option<WatchCenter>,
}

impl WatchSignalerCache {
    /// Record the running watches and drop centers of runs that are no longer running.
    fn set_watches(&mut self, now: Instant, watches: Vec<(String, String)>) {
        self.centers
            .retain(|id, c| watches.iter().any(|(w, r)| w == id && *r == c.run_id));
        self.watches = Some((now, watches));
    }

    /// The listed run of `workflow_id`.
    fn run_of(&self, workflow_id: &str) -> Option<&str> {
        let (_, watches) = self.watches.as_ref()?;
        watches
            .iter()
            .find(|(w, _)| w == workflow_id)
            .map(|(_, r)| r.as_str())
    }

    /// A fresh cached center of the listed run of `workflow_id`; a reused id never matches.
    fn center(&self, workflow_id: &str) -> Option<Option<WatchCenter>> {
        let run = self.run_of(workflow_id)?;
        let c = self.centers.get(workflow_id)?;
        (c.run_id == run && c.fetched_at.elapsed() < WATCH_CENTER_TTL).then_some(c.center)
    }

    fn set_center(&mut self, workflow_id: &str, center: Option<WatchCenter>) {
        if let Some(run_id) = self.run_of(workflow_id).map(str::to_owned) {
            let fetched_at = Instant::now();
            self.centers.insert(
                workflow_id.to_owned(),
                CachedCenter {
                    run_id,
                    fetched_at,
                    center,
                },
            );
        }
    }
}

/// Lists, queries and signals WatchStorm executions over the Temporal client.
#[derive(Clone)]
pub struct TemporalWatchSignaler {
    client: Client,
    cache: Arc<Mutex<WatchSignalerCache>>,
}

impl TemporalWatchSignaler {
    /// Wrap a connected client.
    pub fn new(client: Client) -> Self {
        Self {
            client,
            cache: Arc::new(Mutex::new(WatchSignalerCache::default())),
        }
    }
}

#[async_trait]
impl WatchSignaler for TemporalWatchSignaler {
    async fn list_running_watches(&self) -> anyhow::Result<Vec<String>> {
        {
            let guard = self.cache.lock().await;
            if let Some((fetched_at, watches)) = &guard.watches
                && fetched_at.elapsed() < WATCH_LIST_TTL
            {
                return Ok(watches.iter().map(|(id, _)| id.clone()).collect());
            }
        }
        let mut stream = self
            .client
            .list_workflows(RUNNING_WATCHES_QUERY, WorkflowListOptions::default());
        let mut watches = Vec::new();
        while let Some(execution) = stream.next().await {
            let execution = execution.context("listing running storm watches")?;
            watches.push((execution.id().to_owned(), execution.run_id().to_owned()));
        }
        let ids = watches.iter().map(|(id, _)| id.clone()).collect();
        self.cache.lock().await.set_watches(Instant::now(), watches);
        Ok(ids)
    }

    async fn watch_center(&self, workflow_id: &str) -> anyhow::Result<Option<WatchCenter>> {
        if let Some(center) = self.cache.lock().await.center(workflow_id) {
            return Ok(center);
        }
        let handle = self
            .client
            .get_workflow_handle::<WatchStormWorkflow>(workflow_id);
        let state: WatchStormState = handle
            .query(
                WatchStormWorkflow::get_current_state,
                (),
                WorkflowQueryOptions::default(),
            )
            .await
            .context("querying watch state")?;
        let center = Some(WatchCenter {
            lat: state.lat,
            lng: state.lng,
        });
        self.cache.lock().await.set_center(workflow_id, center);
        Ok(center)
    }

    async fn signal_alert_match(&self, workflow_id: &str, alert_id: &str) -> anyhow::Result<()> {
        let handle = self
            .client
            .get_workflow_handle::<WatchStormWorkflow>(workflow_id);
        handle
            .signal(
                WatchStormWorkflow::alert_match,
                alert_id.to_owned(),
                WorkflowSignalOptions::default(),
            )
            .await
            .context("signalling alert match")?;
        Ok(())
    }
}

/// Keeps the single `level2-pool` workflow running. A running one is reused, a closed one restarts.
pub async fn ensure_level2_pool(client: &Client, task_queue: &str) -> anyhow::Result<()> {
    use radar_types::wire::{LEVEL2_POOL_WORKFLOW_ID, WORKFLOW_LEVEL2_POOL};
    use temporalio_client::{UntypedWorkflow, WorkflowIdConflictPolicy, WorkflowStartOptions};
    use temporalio_common::data_converters::RawValue;
    use temporalio_common::protos::temporal::api::common::v1::Payload;
    let payload = Payload {
        metadata: [("encoding".to_owned(), b"json/plain".to_vec())].into(),
        data: b"{}".to_vec(),
        ..Default::default()
    };
    let options =
        WorkflowStartOptions::new(task_queue.to_owned(), LEVEL2_POOL_WORKFLOW_ID.to_owned())
            .id_conflict_policy(WorkflowIdConflictPolicy::UseExisting)
            .build();
    client
        .start_workflow(
            UntypedWorkflow::new(WORKFLOW_LEVEL2_POOL),
            RawValue::new(vec![payload]),
            options,
        )
        .await
        .context("starting the Level II pool workflow")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reused_watch_id_never_matches_the_old_runs_center() {
        let mut cache = WatchSignalerCache::default();
        let w = |id: &str, run: &str| (id.to_owned(), run.to_owned());
        cache.set_watches(Instant::now(), vec![w("watch-a", "run-1")]);
        let old = WatchCenter {
            lat: 40.0,
            lng: -90.0,
        };
        cache.set_center("watch-a", Some(old));
        assert_eq!(cache.center("watch-a"), Some(Some(old)));

        cache.set_watches(Instant::now(), vec![w("watch-a", "run-2")]);
        assert_eq!(cache.center("watch-a"), None, "new run, new center");
        assert!(cache.centers.is_empty(), "the old run's center is evicted");

        cache.set_center("watch-a", None);
        cache.set_watches(Instant::now(), Vec::new());
        assert!(cache.centers.is_empty(), "stopped watches are evicted");
        cache.set_center("watch-b", Some(old));
        assert!(cache.centers.is_empty(), "unlisted ids are not cached");
    }
}
