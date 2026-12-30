//! Background work has no requesting device. Each activity attempt gets its own trace.
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use radar_core::traces::{Exporter, Kind, exporter, span, span_id};
use serde_json::json;
use temporalio_sdk::interceptors::{
    ActivityInboundInterceptor, ExecuteActivityInput, ExecuteActivityOutput, Next,
};
use temporalio_sdk::{WorkerOptions, WorkerOptionsBuilder};
use uuid::Uuid;

pub(crate) fn options(queue: String) -> WorkerOptionsBuilder {
    let builder = WorkerOptions::new(queue);
    let Some(base) = radar_core::env::var("OTLP_UPSTREAM") else {
        return builder;
    };
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return builder;
    };
    match exporter(&base, &client) {
        Some(tx) => builder.activity_inbound_interceptor(ActivityTraces(tx)),
        None => builder,
    }
}

struct ActivityTraces(Exporter);

impl ActivityInboundInterceptor for ActivityTraces {
    fn execute_activity<'a>(
        &'a self,
        input: ExecuteActivityInput,
        next: Next<'a, ExecuteActivityInput, ExecuteActivityOutput<'a>>,
    ) -> ExecuteActivityOutput<'a> {
        Box::pin(async move {
            let info = input.activity_info();
            let name = info.activity_type.clone();
            let queue = info.task_queue.clone();
            let attempt = info.attempt;
            let wait = info
                .current_attempt_scheduled_time
                .zip(info.started_time)
                .and_then(|(scheduled, started)| started.duration_since(scheduled).ok());
            let start = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let timer = Instant::now();
            let result = next.run(input).await;
            let end = start + timer.elapsed();
            let trace_id = Uuid::new_v4().simple().to_string();
            let root = span_id();
            let scheduled = start.saturating_sub(wait.unwrap_or_default());
            let send = |span| {
                let _ = self.0.try_send(("radar-ng-worker", span));
            };
            let mut activity = span(
                &trace_id,
                &root,
                &name,
                Kind::Consumer,
                scheduled,
                end,
                result.is_err(),
            );
            activity["attributes"] = json!([
                {"key":"task_queue","value":{"stringValue":queue}},
                {"key":"attempt","value":{"intValue":attempt.to_string()}}
            ]);
            send(activity);
            let child = |name: &str, from, to, failed| {
                let mut child = span(
                    &trace_id,
                    &span_id(),
                    name,
                    Kind::Internal,
                    from,
                    to,
                    failed,
                );
                child["parentSpanId"] = json!(root);
                send(child);
            };
            if wait.is_some() {
                child("Queue wait", scheduled, start, false);
            }
            child("Activity execution", start, end, result.is_err());
            tracing::info!(%trace_id, activity=%name,task_queue=%queue,attempt,failed=result.is_err(),"activity_timing");
            result
        })
    }
}
