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
    watches: Option<(Instant, Vec<String>)>,
    centers: HashMap<String, (Instant, Option<WatchCenter>)>,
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
            if let Some((fetched_at, ids)) = &guard.watches
                && fetched_at.elapsed() < WATCH_LIST_TTL
            {
                return Ok(ids.clone());
            }
        }
        let mut stream = self
            .client
            .list_workflows(RUNNING_WATCHES_QUERY, WorkflowListOptions::default());
        let mut ids = Vec::new();
        while let Some(execution) = stream.next().await {
            ids.push(
                execution
                    .context("listing running storm watches")?
                    .id()
                    .to_owned(),
            );
        }
        let mut guard = self.cache.lock().await;
        guard.watches = Some((Instant::now(), ids.clone()));
        Ok(ids)
    }

    async fn watch_center(&self, workflow_id: &str) -> anyhow::Result<Option<WatchCenter>> {
        {
            let guard = self.cache.lock().await;
            if let Some((fetched_at, center)) = guard.centers.get(workflow_id)
                && fetched_at.elapsed() < WATCH_CENTER_TTL
            {
                return Ok(*center);
            }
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
        let mut guard = self.cache.lock().await;
        guard
            .centers
            .insert(workflow_id.to_owned(), (Instant::now(), center));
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
