//! Schedule watchdog (spec section 7). Runs only on the seeding pool.
//!
//! Emits `TEMPORAL_SCHEDULE_STALLED` once per process for each wedged timer value and, unless
//! `WATCHDOG_AUTO_RECOVER=0`, performs bounded self-healing for the two Temporal failure modes
//! observed after database/control-plane restarts:
//! 1. Skipped scheduler timers (`running == 0`, overdue beyond `max(2 * interval, MIN_STALL_AGE)`):
//!    calls `AdminService/RefreshWorkflowTasks` on `temporal-sys-scheduler:<id>`.
//! 2. Expired zombie running workflows (`running > 0`, running past `execution_timeout + ZOMBIE_GRACE`):
//!    terminates the stuck execution so the `Skip` schedule can resume on its next tick.
//!
//! Recovery is cooldown-gated per key (`RECOVERY_COOLDOWN`) so the watchdog never thrashes.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use futures::future::join_all;
use radar_types::retry::LEVEL2_TICK;
use radar_types::schedules::{ScheduleDef, all_schedules};
use radar_types::wire::LEVEL2_POOL_WORKFLOW_ID;
use temporalio_client::grpc::WorkflowService;
use temporalio_client::schedules::ScheduleDescriptionAction;
use temporalio_client::{
    Client, NamespacedClient, RpcOptions, WorkflowDescribeOptions, WorkflowExecutionInfo,
    WorkflowExecutionStatus, WorkflowTerminateOptions,
};
use temporalio_common::protos::temporal::api::common::v1::WorkflowExecution;
use temporalio_common::protos::temporal::api::workflow::v1::PendingActivityInfo;
use temporalio_common::protos::temporal::api::workflowservice::v1::DescribeNamespaceRequest;

/// Time between sweeps (`CHECK_EVERY`).
pub const CHECK_EVERY: Duration = Duration::from_secs(60);
/// Per-describe timeout (`RPC_TIMEOUT`).
pub const RPC_TIMEOUT: Duration = Duration::from_secs(15);
/// A timer more than this many intervals overdue is a stall (`OVERDUE_INTERVALS`).
pub const OVERDUE_INTERVALS: u32 = 2;
/// Minimum overdue duration before auto-recovery fires (`MIN_STALL_AGE`).
pub const MIN_STALL_AGE: Duration = Duration::from_secs(5 * 60);
/// Grace past `execution_timeout` before a still-running workflow is treated as a zombie.
pub const ZOMBIE_GRACE: Duration = Duration::from_secs(5 * 60);
/// Maximum time a pending `level2-pool` activity may go without progress before recovery fires.
pub const LEVEL2_POOL_MAX_ACTIVITY_AGE: Duration =
    Duration::from_secs(LEVEL2_TICK.start_to_close_s + ZOMBIE_GRACE.as_secs());
/// Per-key cooldown between automatic recovery attempts.
pub const RECOVERY_COOLDOWN: Duration = Duration::from_secs(10 * 60);
/// Env var to disable automatic watchdog recovery (`0` or `false`).
pub const ENV_AUTO_RECOVER: &str = "WATCHDOG_AUTO_RECOVER";
/// Workflow ID prefix of Temporal V1 scheduler system workflows.
const SCHEDULER_WF_PREFIX: &str = "temporal-sys-scheduler:";
/// Internal Temporal AdminService RPC path used by `tdbg workflow refresh-tasks`.
const REFRESH_WORKFLOW_TASKS_PATH: &str =
    "/temporal.server.api.adminservice.v1.AdminService/RefreshWorkflowTasks";

/// Minimal protobuf mirror of `temporal.server.api.adminservice.v1.RefreshWorkflowTasksRequest`
/// (verified against `temporalio/temporal@v1.32.3`).
#[derive(Clone, PartialEq, prost::Message)]
struct RefreshWorkflowTasksRequest {
    #[prost(message, optional, tag = "2")]
    execution: Option<WorkflowExecution>,
    #[prost(string, tag = "3")]
    namespace_id: String,
}

/// Minimal protobuf mirror of `temporal.server.api.adminservice.v1.RefreshWorkflowTasksResponse`.
#[derive(Clone, PartialEq, prost::Message)]
struct RefreshWorkflowTasksResponse {}

/// Tracks per-key cooldowns for automatic recovery attempts.
#[derive(Debug, Default)]
pub struct RecoveryTracker {
    last_attempt: HashMap<String, SystemTime>,
}

impl RecoveryTracker {
    /// Returns `true` when `key` has never been attempted or its cooldown has elapsed.
    pub fn can_attempt(&self, key: &str, now: SystemTime) -> bool {
        match self.last_attempt.get(key) {
            None => true,
            Some(prev) => now
                .duration_since(*prev)
                .is_ok_and(|elapsed| elapsed >= RECOVERY_COOLDOWN),
        }
    }

    /// Record a recovery attempt for `key` at `now`.
    pub fn record(&mut self, key: &str, now: SystemTime) {
        self.last_attempt.insert(key.to_owned(), now);
    }
}

/// Shared mutable state across watchdog sweeps.
pub struct WatchdogState {
    reported: Mutex<HashMap<String, SystemTime>>,
    recovery: Mutex<RecoveryTracker>,
    namespace_id: tokio::sync::Mutex<Option<String>>,
    auto_recover: bool,
}

impl WatchdogState {
    /// Build state from process env (`WATCHDOG_AUTO_RECOVER`, default enabled).
    pub fn from_env() -> Self {
        let raw = std::env::var(ENV_AUTO_RECOVER).ok();
        Self::new(auto_recover_enabled(raw.as_deref()))
    }

    /// Build state with an explicit auto-recovery flag.
    pub fn new(auto_recover: bool) -> Self {
        Self {
            reported: Mutex::new(HashMap::new()),
            recovery: Mutex::new(RecoveryTracker::default()),
            namespace_id: tokio::sync::Mutex::new(None),
            auto_recover,
        }
    }
}

/// Parses `WATCHDOG_AUTO_RECOVER`. Enabled by default; `"0"` or `"false"` disables.
pub fn auto_recover_enabled(raw: Option<&str>) -> bool {
    !matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "false")
    )
}

/// Stall predicate (spec 7.1): true only when the next timer is strictly older than two intervals, there
/// is no running action, and at least one next time is known.
pub fn is_wedged(
    next_action_times: &[SystemTime],
    running_actions: usize,
    interval: Duration,
    now: SystemTime,
) -> bool {
    let Some(first) = next_action_times.first() else {
        return false;
    };
    if running_actions > 0 {
        return false;
    }
    let overdue = interval
        .checked_mul(OVERDUE_INTERVALS)
        .and_then(|span| first.checked_add(span));
    overdue.is_some_and(|limit| limit < now)
}

/// True when a running workflow execution is strictly past `execution_timeout + ZOMBIE_GRACE`.
pub fn is_zombie_execution(
    status: WorkflowExecutionStatus,
    start_time: Option<SystemTime>,
    execution_timeout: Duration,
    now: SystemTime,
) -> bool {
    if status != WorkflowExecutionStatus::Running || execution_timeout.is_zero() {
        return false;
    }
    let Some(started) = start_time else {
        return false;
    };
    execution_timeout
        .checked_add(ZOMBIE_GRACE)
        .and_then(|span| started.checked_add(span))
        .is_some_and(|limit| limit < now)
}

/// Minimum overdue seconds before a stalled schedule triggers automatic timer refresh.
pub fn auto_recover_overdue_threshold(interval: Duration) -> Duration {
    interval
        .saturating_mul(OVERDUE_INTERVALS)
        .max(MIN_STALL_AGE)
}

/// What one observation of a schedule says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    /// Paused by an operator. Not a stall.
    Paused,
    /// Not wedged. `future` is the next timer when it lies in the future.
    Healthy { future: Option<SystemTime> },
    /// Wedged on the timer `next`.
    Stalled { next: SystemTime },
}

/// Classify one describe result (spec 7.2 steps 1 to 3).
pub fn observe(
    paused: bool,
    next_action_times: &[SystemTime],
    running_actions: usize,
    interval: Duration,
    now: SystemTime,
) -> Observation {
    if paused {
        return Observation::Paused;
    }
    if is_wedged(next_action_times, running_actions, interval, now) {
        return Observation::Stalled {
            next: next_action_times[0],
        };
    }
    let future = next_action_times.first().copied().filter(|t| *t > now);
    Observation::Healthy { future }
}

/// Apply an observation to the per-process suppression map. Returns true when an event should be emitted.
///
/// A paused schedule or a future timer clears suppression. A running action neither clears it nor emits.
/// The same timer is reported once. Recording happens before the caller logs.
pub fn apply_observation(
    reported: &mut HashMap<String, SystemTime>,
    schedule_id: &str,
    observation: &Observation,
) -> bool {
    match observation {
        Observation::Paused => {
            reported.remove(schedule_id);
            false
        }
        Observation::Healthy { future: Some(_) } => {
            reported.remove(schedule_id);
            false
        }
        Observation::Healthy { future: None } => false,
        Observation::Stalled { next } => {
            if reported.get(schedule_id) == Some(next) {
                return false;
            }
            reported.insert(schedule_id.to_owned(), *next);
            true
        }
    }
}

fn iso(time: SystemTime) -> String {
    let dt: DateTime<Utc> = time.into();
    dt.to_rfc3339()
}

/// Log a failed observation as WARNING with a safe label (spec 7.2). Never carries message text.
fn observation_failed(schedule_id: &str, label: &str) {
    tracing::warn!(
        event = "TEMPORAL_SCHEDULE_OBSERVATION_FAILED",
        schedule_id = schedule_id,
        error = label,
        operator_action = "inspect_schedule_observation",
        "schedule observation failed"
    );
}

/// Build plaintext gRPC endpoint for Temporal AdminService from env, or `None` when TLS is enabled.
fn temporal_admin_endpoint() -> Option<String> {
    let tls_raw = std::env::var("TEMPORAL_TLS").ok();
    if matches!(
        tls_raw
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref(),
        Some("1" | "true")
    ) {
        return None;
    }
    let addr = std::env::var("TEMPORAL_ADDRESS").unwrap_or_else(|_| "localhost:7233".to_owned());
    let addr = addr.trim();
    if addr.is_empty() {
        return None;
    }
    if addr.contains("://") {
        Some(addr.to_owned())
    } else {
        Some(format!("http://{addr}"))
    }
}

/// Lazily resolve and cache the Temporal namespace ID required by `AdminService/RefreshWorkflowTasks`.
async fn resolve_namespace_id(
    client: &Client,
    cache: &tokio::sync::Mutex<Option<String>>,
) -> Result<String, String> {
    let mut guard = cache.lock().await;
    if let Some(id) = guard.as_ref() {
        return Ok(id.clone());
    }
    let namespace = NamespacedClient::namespace(client);
    let mut svc = client.clone();
    let req = tonic::Request::new(DescribeNamespaceRequest {
        namespace,
        ..Default::default()
    });
    let resp = tokio::time::timeout(
        RPC_TIMEOUT,
        WorkflowService::describe_namespace(&mut svc, req),
    )
    .await
    .map_err(|_| "describe_namespace deadline exceeded".to_owned())?
    .map_err(|e| format!("describe_namespace failed: {}", e.code()))?;
    let id = resp
        .into_inner()
        .namespace_info
        .map(|n| n.id)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "describe_namespace returned empty namespace id".to_owned())?;
    *guard = Some(id.clone());
    Ok(id)
}

/// True when a pending activity's last progress timestamp is strictly older than `max_age`.
pub fn is_stuck_pending_activity(
    last_progress: Option<SystemTime>,
    max_age: Duration,
    now: SystemTime,
) -> bool {
    let Some(last) = last_progress else {
        return false;
    };
    last.checked_add(max_age).is_some_and(|limit| limit < now)
}

fn proto_timestamp_to_system_time(ts: &prost_wkt_types::Timestamp) -> Option<SystemTime> {
    if ts.seconds < 0 || ts.nanos < 0 {
        return None;
    }
    UNIX_EPOCH.checked_add(Duration::new(ts.seconds as u64, ts.nanos as u32))
}

/// Prefer heartbeat over start over schedule time so actively heartbeating activities stay healthy.
fn pending_activity_last_progress(act: &PendingActivityInfo) -> Option<SystemTime> {
    act.last_heartbeat_time
        .as_ref()
        .or(act.last_started_time.as_ref())
        .or(act.scheduled_time.as_ref())
        .and_then(proto_timestamp_to_system_time)
}

/// Invoke `AdminService/RefreshWorkflowTasks` on any workflow execution.
async fn refresh_workflow_tasks(
    endpoint: &str,
    namespace_id: &str,
    workflow_id: &str,
) -> Result<(), String> {
    let channel = tonic::transport::Endpoint::from_shared(endpoint.to_owned())
        .map_err(|e| format!("invalid endpoint: {e}"))?
        .connect_timeout(RPC_TIMEOUT)
        .timeout(RPC_TIMEOUT)
        .connect()
        .await
        .map_err(|e| format!("connect failed: {e}"))?;
    let mut grpc = tonic::client::Grpc::new(channel);
    grpc.ready()
        .await
        .map_err(|e| format!("channel not ready: {e}"))?;
    let req = RefreshWorkflowTasksRequest {
        execution: Some(WorkflowExecution {
            workflow_id: workflow_id.to_owned(),
            run_id: String::new(),
        }),
        namespace_id: namespace_id.to_owned(),
    };
    let path = tonic::codegen::http::uri::PathAndQuery::from_static(REFRESH_WORKFLOW_TASKS_PATH);
    let codec = tonic_prost::ProstCodec::<
        RefreshWorkflowTasksRequest,
        RefreshWorkflowTasksResponse,
    >::default();
    tokio::time::timeout(
        RPC_TIMEOUT,
        grpc.unary(tonic::Request::new(req), path, codec),
    )
    .await
    .map_err(|_| "refresh_workflow_tasks deadline exceeded".to_owned())?
    .map_err(|e| format!("refresh_workflow_tasks failed: {}", e.code()))?;
    Ok(())
}

/// Invoke `AdminService/RefreshWorkflowTasks` on `temporal-sys-scheduler:<schedule_id>`.
async fn refresh_scheduler_workflow_tasks(
    endpoint: &str,
    namespace_id: &str,
    schedule_id: &str,
) -> Result<(), String> {
    let workflow_id = format!("{SCHEDULER_WF_PREFIX}{schedule_id}");
    refresh_workflow_tasks(endpoint, namespace_id, &workflow_id).await
}

/// Try to re-arm a stalled schedule's skipped Temporal timer.
async fn try_recover_stalled_schedule(
    client: &Client,
    def: &ScheduleDef,
    state: &WatchdogState,
    overdue_secs: u64,
    now: SystemTime,
) {
    let allowed = {
        let mut tracker = state
            .recovery
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !tracker.can_attempt(def.id, now) {
            return;
        }
        tracker.record(def.id, now);
        true
    };
    if !allowed {
        return;
    }

    let Some(endpoint) = temporal_admin_endpoint() else {
        tracing::warn!(
            event = "TEMPORAL_SCHEDULE_RECOVERY_SKIPPED",
            schedule_id = def.id,
            reason = "tls_or_empty_endpoint",
            "skipping AdminService/RefreshWorkflowTasks because TEMPORAL_TLS is enabled or endpoint is unset"
        );
        return;
    };

    let result = match resolve_namespace_id(client, &state.namespace_id).await {
        Ok(ns_id) => refresh_scheduler_workflow_tasks(&endpoint, &ns_id, def.id).await,
        Err(err) => Err(err),
    };

    match result {
        Ok(()) => {
            tracing::warn!(
                event = "TEMPORAL_SCHEDULE_AUTO_RECOVERED",
                schedule_id = def.id,
                overdue_seconds = overdue_secs,
                method = "AdminService/RefreshWorkflowTasks",
                "re-armed stalled Temporal schedule {} (was overdue {}s)",
                def.id,
                overdue_secs
            );
        }
        Err(err) => {
            tracing::error!(
                event = "TEMPORAL_SCHEDULE_RECOVERY_FAILED",
                schedule_id = def.id,
                overdue_seconds = overdue_secs,
                error = %err,
                "failed to re-arm stalled Temporal schedule {}",
                def.id
            );
        }
    }
}

/// Detect and terminate expired zombie running workflows that block `Skip` schedules.
async fn check_running_zombies(
    client: &Client,
    def: &ScheduleDef,
    running_actions: &[temporalio_client::schedules::ScheduleRunningAction],
    state: &WatchdogState,
    now: SystemTime,
) {
    if def.execution_timeout_s == 0 {
        return;
    }
    let timeout = Duration::from_secs(def.execution_timeout_s);
    for action in running_actions {
        let wf_handle = WorkflowExecutionInfo::builder()
            .namespace(NamespacedClient::namespace(client))
            .workflow_id(action.workflow_id.clone())
            .run_id(action.run_id.clone())
            .build()
            .bind_untyped(client.clone());
        let desc = match tokio::time::timeout(
            RPC_TIMEOUT,
            wf_handle.describe(WorkflowDescribeOptions::default()),
        )
        .await
        {
            Ok(Ok(d)) => d,
            Ok(Err(_)) => continue,
            Err(_) => {
                observation_failed(def.id, "RPCError[DEADLINE_EXCEEDED]");
                continue;
            }
        };
        if !is_zombie_execution(desc.status(), desc.start_time(), timeout, now) {
            continue;
        }
        tracing::error!(
            event = "TEMPORAL_ZOMBIE_WORKFLOW_DETECTED",
            schedule_id = def.id,
            workflow_id = %action.workflow_id,
            run_id = %action.run_id,
            execution_timeout_s = def.execution_timeout_s,
            automatic_recovery = state.auto_recover,
            "detected expired zombie workflow {} for schedule {}",
            action.workflow_id,
            def.id
        );
        if !state.auto_recover {
            continue;
        }
        let key = format!("zombie:{}", action.workflow_id);
        let allowed = {
            let mut tracker = state
                .recovery
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !tracker.can_attempt(&key, now) {
                continue;
            }
            tracker.record(&key, now);
            true
        };
        if !allowed {
            continue;
        }
        let opts = WorkflowTerminateOptions::builder()
            .reason("watchdog: running past execution_timeout after unfired Temporal timer")
            .build();
        match tokio::time::timeout(RPC_TIMEOUT, wf_handle.terminate(opts)).await {
            Ok(Ok(())) => {
                tracing::warn!(
                    event = "TEMPORAL_ZOMBIE_WORKFLOW_TERMINATED",
                    schedule_id = def.id,
                    workflow_id = %action.workflow_id,
                    run_id = %action.run_id,
                    "terminated expired zombie workflow {} for schedule {}",
                    action.workflow_id,
                    def.id
                );
            }
            Ok(Err(err)) => {
                tracing::error!(
                    event = "TEMPORAL_ZOMBIE_WORKFLOW_TERMINATE_FAILED",
                    schedule_id = def.id,
                    workflow_id = %action.workflow_id,
                    run_id = %action.run_id,
                    error = %err,
                    "failed to terminate expired zombie workflow {}",
                    action.workflow_id
                );
            }
            Err(_) => {
                tracing::error!(
                    event = "TEMPORAL_ZOMBIE_WORKFLOW_TERMINATE_FAILED",
                    schedule_id = def.id,
                    workflow_id = %action.workflow_id,
                    run_id = %action.run_id,
                    error = "RPCError[DEADLINE_EXCEEDED]",
                    "timed out terminating expired zombie workflow {}",
                    action.workflow_id
                );
            }
        }
    }
}

/// Describe one schedule, emit `TEMPORAL_SCHEDULE_STALLED` when newly wedged, and attempt bounded
/// self-healing when enabled. Observation errors are logged as WARNING and never propagate.
pub async fn check_schedule(
    client: &Client,
    def: &ScheduleDef,
    state: &WatchdogState,
    now: SystemTime,
) {
    let interval = Duration::from_secs(def.interval_s);
    let handle = client.get_schedule_handle(def.id);
    let description =
        match tokio::time::timeout(RPC_TIMEOUT, handle.describe(RpcOptions::default())).await {
            Ok(Ok(description)) => description,
            Ok(Err(_)) => {
                observation_failed(def.id, "Error");
                return;
            }
            Err(_) => {
                observation_failed(def.id, "RPCError[DEADLINE_EXCEEDED]");
                return;
            }
        };

    let next = description.future_action_times();
    let running_actions = description.running_actions();
    let running = running_actions.len();
    let observation = observe(description.paused(), &next, running, interval, now);
    let emit = {
        let mut map = state
            .reported
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        apply_observation(&mut map, def.id, &observation)
    };
    if let Observation::Stalled { next } = &observation {
        let overdue = now.duration_since(*next).map(|d| d.as_secs()).unwrap_or(0);
        if emit {
            let (workflow_name, task_queue) = match description.action() {
                ScheduleDescriptionAction::StartWorkflow(action) => (
                    action.workflow_type().to_owned(),
                    action.task_queue().to_owned(),
                ),
                // The action enum is non-exhaustive. Any other action type is still reported as stalled.
                _ => ("unknown".to_owned(), String::new()),
            };
            tracing::error!(
                event = "TEMPORAL_SCHEDULE_STALLED",
                schedule_id = def.id,
                workflow_name = %workflow_name,
                task_queue = %task_queue,
                next_action_time = %iso(*next),
                overdue_seconds = overdue,
                interval_seconds = def.interval_s,
                automatic_recovery = state.auto_recover,
                operator_action = "inspect_temporal_timer_dlq",
                "TEMPORAL_SCHEDULE_STALLED schedule {} next action {} overdue {}s (workflow {} on {}); automatic_recovery={}, inspect the timer and its dead-letter queue",
                def.id,
                iso(*next),
                overdue,
                workflow_name,
                task_queue,
                state.auto_recover
            );
        }
        if state.auto_recover && overdue >= auto_recover_overdue_threshold(interval).as_secs() {
            try_recover_stalled_schedule(client, def, state, overdue, now).await;
        }
    } else if !description.paused() && running > 0 {
        check_running_zombies(client, def, &running_actions, state, now).await;
    }
}

/// Check the singleton `level2-pool` workflow for pending activities whose timeout timer was skipped
/// by Temporal (e.g. `level2_tick` stuck in `Started` past `LEVEL2_POOL_MAX_ACTIVITY_AGE`).
pub async fn check_level2_pool(client: &Client, state: &WatchdogState, now: SystemTime) {
    let wf_handle = WorkflowExecutionInfo::builder()
        .namespace(NamespacedClient::namespace(client))
        .workflow_id(LEVEL2_POOL_WORKFLOW_ID.to_owned())
        .run_id(String::new())
        .build()
        .bind_untyped(client.clone());
    let desc = match tokio::time::timeout(
        RPC_TIMEOUT,
        wf_handle.describe(WorkflowDescribeOptions::default()),
    )
    .await
    {
        Ok(Ok(d)) => d,
        // `level2-pool` is absent when Level II is not deployed; stay quiet.
        Ok(Err(_)) => return,
        Err(_) => {
            observation_failed(LEVEL2_POOL_WORKFLOW_ID, "RPCError[DEADLINE_EXCEEDED]");
            return;
        }
    };
    if desc.status() != WorkflowExecutionStatus::Running {
        return;
    }
    let Some((act, last_progress)) =
        desc.raw_description
            .pending_activities
            .iter()
            .find_map(|act| {
                let last = pending_activity_last_progress(act);
                is_stuck_pending_activity(last, LEVEL2_POOL_MAX_ACTIVITY_AGE, now)
                    .then_some((act, last?))
            })
    else {
        return;
    };
    let age_secs = now
        .duration_since(last_progress)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let activity_type = act
        .activity_type
        .as_ref()
        .map_or("unknown", |t| t.name.as_str());
    tracing::error!(
        event = "TEMPORAL_LEVEL2_POOL_STALLED",
        workflow_id = LEVEL2_POOL_WORKFLOW_ID,
        activity_id = %act.activity_id,
        activity_type = %activity_type,
        age_seconds = age_secs,
        automatic_recovery = state.auto_recover,
        "detected stalled activity {} ({}) on {} (no progress for {}s)",
        act.activity_id,
        activity_type,
        LEVEL2_POOL_WORKFLOW_ID,
        age_secs
    );
    if !state.auto_recover {
        return;
    }
    let key = format!("workflow:{LEVEL2_POOL_WORKFLOW_ID}");
    let allowed = {
        let mut tracker = state
            .recovery
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !tracker.can_attempt(&key, now) {
            return;
        }
        tracker.record(&key, now);
        true
    };
    if !allowed {
        return;
    }
    let Some(endpoint) = temporal_admin_endpoint() else {
        tracing::warn!(
            event = "TEMPORAL_LEVEL2_POOL_RECOVERY_SKIPPED",
            workflow_id = LEVEL2_POOL_WORKFLOW_ID,
            reason = "tls_or_empty_endpoint",
            "skipping AdminService/RefreshWorkflowTasks for {} because TEMPORAL_TLS is enabled or endpoint is unset",
            LEVEL2_POOL_WORKFLOW_ID
        );
        return;
    };
    let result = match resolve_namespace_id(client, &state.namespace_id).await {
        Ok(ns_id) => refresh_workflow_tasks(&endpoint, &ns_id, LEVEL2_POOL_WORKFLOW_ID).await,
        Err(err) => Err(err),
    };
    match result {
        Ok(()) => {
            tracing::warn!(
                event = "TEMPORAL_LEVEL2_POOL_AUTO_RECOVERED",
                workflow_id = LEVEL2_POOL_WORKFLOW_ID,
                activity_id = %act.activity_id,
                activity_type = %activity_type,
                age_seconds = age_secs,
                method = "AdminService/RefreshWorkflowTasks",
                "re-armed stalled {} workflow (activity {} was stuck {}s)",
                LEVEL2_POOL_WORKFLOW_ID,
                act.activity_id,
                age_secs
            );
        }
        Err(err) => {
            tracing::error!(
                event = "TEMPORAL_LEVEL2_POOL_RECOVERY_FAILED",
                workflow_id = LEVEL2_POOL_WORKFLOW_ID,
                activity_id = %act.activity_id,
                activity_type = %activity_type,
                age_seconds = age_secs,
                error = %err,
                "failed to re-arm stalled {} workflow",
                LEVEL2_POOL_WORKFLOW_ID
            );
        }
    }
}

/// Watch every schedule forever. Each sweep runs the checks concurrently so one slow describe cannot hold up
/// the others.
pub async fn watch_schedules(client: Client, schedules: Vec<ScheduleDef>) {
    let state = WatchdogState::from_env();
    loop {
        tokio::time::sleep(CHECK_EVERY).await;
        let now = SystemTime::now();
        join_all(
            schedules
                .iter()
                .map(|def| check_schedule(&client, def, &state, now)),
        )
        .await;
        check_level2_pool(&client, &state, now).await;
    }
}

/// The schedules the watchdog observes: every definition in `radar_types::schedules::all_schedules`.
pub fn watched_schedules() -> Vec<ScheduleDef> {
    all_schedules()
}

/// Seconds since the Unix epoch, for tests and logs.
pub fn epoch_seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    const INTERVAL: Duration = Duration::from_secs(60);

    #[test]
    fn empty_next_times_are_never_wedged() {
        assert!(!is_wedged(&[], 0, INTERVAL, at(10_000)));
    }

    #[test]
    fn running_action_is_never_wedged() {
        assert!(!is_wedged(&[at(0)], 1, INTERVAL, at(10_000)));
    }

    #[test]
    fn future_timer_is_not_wedged() {
        assert!(!is_wedged(&[at(10_100)], 0, INTERVAL, at(10_000)));
    }

    #[test]
    fn wedged_only_when_strictly_older_than_two_intervals() {
        let now = at(1_000);
        // exactly 2 intervals old: not strictly older
        assert!(!is_wedged(&[at(880)], 0, INTERVAL, now));
        // older by one second
        assert!(is_wedged(&[at(879)], 0, INTERVAL, now));
    }

    #[test]
    fn observation_reports_each_timer_once() {
        let mut reported = HashMap::new();
        let stalled = observe(false, &[at(0)], 0, INTERVAL, at(1_000));
        assert!(apply_observation(&mut reported, "nowcast", &stalled));
        assert!(
            !apply_observation(&mut reported, "nowcast", &stalled),
            "same timer is suppressed"
        );
    }

    #[test]
    fn future_timer_clears_suppression_so_a_later_stall_is_reported() {
        let mut reported = HashMap::new();
        let stalled = observe(false, &[at(0)], 0, INTERVAL, at(1_000));
        assert!(apply_observation(&mut reported, "nowcast", &stalled));
        let healthy = observe(false, &[at(2_000)], 0, INTERVAL, at(1_000));
        assert!(!apply_observation(&mut reported, "nowcast", &healthy));
        assert!(
            apply_observation(&mut reported, "nowcast", &stalled),
            "re-reported after the clearing event"
        );
    }

    #[test]
    fn running_action_neither_clears_nor_emits() {
        let mut reported = HashMap::new();
        let stalled = observe(false, &[at(0)], 0, INTERVAL, at(1_000));
        assert!(apply_observation(&mut reported, "nowcast", &stalled));
        let running = observe(false, &[at(0)], 1, INTERVAL, at(1_000));
        assert!(!apply_observation(&mut reported, "nowcast", &running));
        assert!(
            !apply_observation(&mut reported, "nowcast", &stalled),
            "suppression survives a running action"
        );
    }

    #[test]
    fn paused_schedule_clears_suppression_and_emits_nothing() {
        let mut reported = HashMap::new();
        let stalled = observe(false, &[at(0)], 0, INTERVAL, at(1_000));
        apply_observation(&mut reported, "nowcast", &stalled);
        let paused = observe(true, &[at(0)], 0, INTERVAL, at(1_000));
        assert_eq!(paused, Observation::Paused);
        assert!(!apply_observation(&mut reported, "nowcast", &paused));
        assert!(apply_observation(&mut reported, "nowcast", &stalled));
    }

    #[test]
    fn stall_is_per_schedule() {
        let mut reported = HashMap::new();
        let stalled = observe(false, &[at(0)], 0, INTERVAL, at(1_000));
        assert!(apply_observation(&mut reported, "a", &stalled));
        assert!(apply_observation(&mut reported, "b", &stalled));
    }

    #[test]
    fn watched_set_is_the_full_schedule_list() {
        assert_eq!(watched_schedules().len(), 30);
    }

    #[test]
    fn zombie_detection_requires_running_timeout_and_grace() {
        let timeout = Duration::from_secs(720);
        let start = at(1_000);
        let limit = 1_000 + 720 + ZOMBIE_GRACE.as_secs();
        assert!(!is_zombie_execution(
            WorkflowExecutionStatus::Completed,
            Some(start),
            timeout,
            at(limit + 60),
        ));
        assert!(!is_zombie_execution(
            WorkflowExecutionStatus::Running,
            Some(start),
            Duration::ZERO,
            at(limit + 60),
        ));
        assert!(!is_zombie_execution(
            WorkflowExecutionStatus::Running,
            None,
            timeout,
            at(limit + 60),
        ));
        assert!(!is_zombie_execution(
            WorkflowExecutionStatus::Running,
            Some(start),
            timeout,
            at(limit - 1),
        ));
        assert!(!is_zombie_execution(
            WorkflowExecutionStatus::Running,
            Some(start),
            timeout,
            at(limit),
        ));
        assert!(is_zombie_execution(
            WorkflowExecutionStatus::Running,
            Some(start),
            timeout,
            at(limit + 1),
        ));
    }

    #[test]
    fn recovery_tracker_enforces_cooldown() {
        let mut tracker = RecoveryTracker::default();
        assert!(tracker.can_attempt("mrms", at(100)));
        tracker.record("mrms", at(100));
        assert!(!tracker.can_attempt("mrms", at(100 + RECOVERY_COOLDOWN.as_secs() - 1)));
        assert!(tracker.can_attempt("mrms", at(100 + RECOVERY_COOLDOWN.as_secs())));
        assert!(tracker.can_attempt("alerts", at(101)));
    }

    #[test]
    fn auto_recover_env_defaults_on_and_respects_opt_out() {
        assert!(auto_recover_enabled(None));
        assert!(auto_recover_enabled(Some("1")));
        assert!(auto_recover_enabled(Some("true")));
        assert!(auto_recover_enabled(Some("")));
        assert!(!auto_recover_enabled(Some("0")));
        assert!(!auto_recover_enabled(Some("false")));
        assert!(!auto_recover_enabled(Some("FALSE")));
    }

    #[test]
    fn auto_recover_threshold_has_five_minute_floor() {
        assert_eq!(
            auto_recover_overdue_threshold(Duration::from_secs(60)),
            MIN_STALL_AGE
        );
        assert_eq!(
            auto_recover_overdue_threshold(Duration::from_secs(300)),
            Duration::from_secs(600)
        );
    }

    #[test]
    fn refresh_workflow_tasks_request_matches_temporal_proto_tags() {
        let req = RefreshWorkflowTasksRequest {
            execution: Some(WorkflowExecution {
                workflow_id: "temporal-sys-scheduler:ingest-mrms-base".into(),
                run_id: String::new(),
            }),
            namespace_id: "ns-123".into(),
        };
        let bytes = req.encode_to_vec();
        // Field 2 (length-delimited): tag = (2 << 3) | 2 = 0x12
        assert_eq!(bytes[0], 0x12);
        // Field 3 (length-delimited): tag = (3 << 3) | 2 = 0x1a
        assert!(bytes.windows(8).any(|w| w == b"\x1a\x06ns-123"));
        let decoded = RefreshWorkflowTasksRequest::decode(bytes.as_slice()).unwrap();
        assert_eq!(decoded, req);
    }

    #[test]
    fn stuck_pending_activity_uses_strict_age_boundary() {
        let max_age = LEVEL2_POOL_MAX_ACTIVITY_AGE;
        let last = at(1_000);
        let limit = 1_000 + max_age.as_secs();
        assert!(!is_stuck_pending_activity(None, max_age, at(limit + 60)));
        assert!(!is_stuck_pending_activity(
            Some(last),
            max_age,
            at(limit - 1)
        ));
        assert!(!is_stuck_pending_activity(Some(last), max_age, at(limit)));
        assert!(is_stuck_pending_activity(
            Some(last),
            max_age,
            at(limit + 1)
        ));
    }

    #[test]
    fn pending_activity_progress_prefers_heartbeat_then_started_then_scheduled() {
        let ts = |s: i64| {
            Some(prost_wkt_types::Timestamp {
                seconds: s,
                nanos: 0,
            })
        };
        let mut act = PendingActivityInfo {
            scheduled_time: ts(100),
            ..Default::default()
        };
        assert_eq!(pending_activity_last_progress(&act), Some(at(100)));
        act.last_started_time = ts(200);
        assert_eq!(pending_activity_last_progress(&act), Some(at(200)));
        act.last_heartbeat_time = ts(300);
        assert_eq!(pending_activity_last_progress(&act), Some(at(300)));
    }
}
