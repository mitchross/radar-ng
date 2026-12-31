import type { TransactionSample } from "./timings";

type Platform = "ios" | "android" | "web";
type Trace = { op?: string; trace_id: string; span_id: string; status?: string };
type Phase = Trace & { start_timestamp: number; timestamp?: number; parent_span_id?: string };
type Transaction = {
  type: "transaction";
  transaction: string;
  start_timestamp: number;
  timestamp: number;
  contexts: { trace: Trace };
  spans: (Phase & { data: Record<string, never> })[];
};

// Reserve room for crashes on the shared project key during tile and frame bursts.
export function performanceTransactions(capture: (event: Transaction) => void, uuid: () => string) {
  const next = new Map<TransactionSample["operation"], number>();
  const sent: number[] = [];
  const id = () => uuid().replaceAll("-", "").toLowerCase();
  return (platform: Platform, sample: TransactionSample, responseMs?: number) => {
    const now = Date.now();
    if (now < (next.get(sample.operation) ?? 0)) return;
    while (sent.length && sent[0] <= now - 60_000) sent.shift();
    if (sent.length >= 20) return;
    sent.push(now);
    next.set(sample.operation, now + 10_000);
    const [, trace_id = id(), parent] = sample.traceparent?.split("-") ?? [];
    const span_id = sample.operation === "readout" || !parent ? id().slice(-16) : parent;
    const start = sample.started_ms ?? now - sample.ms;
    const spans: Transaction["spans"] = [];
    function phase(op: string, from: number, to: number) {
      if (to <= from) return;
      spans.push({ op, trace_id, parent_span_id: span_id, span_id: id().slice(-16), data: {},
        start_timestamp: (start + from) / 1000, timestamp: (start + to) / 1000 });
    }
    const wait = sample.operation === "readout" ? sample.waitMs : 0;
    const processed = sample.operation === "readout" ? sample.processedMs : sample.ms;
    phase("radar.wait", 0, wait);
    if (responseMs !== undefined) {
      phase("radar.fetch", wait, responseMs);
      phase("radar.process", responseMs, processed);
    }
    phase("radar.display", processed, sample.ms);
    capture({
      type: "transaction",
      transaction: `${platform} / ${sample.operation}`,
      start_timestamp: start / 1000,
      timestamp: (start + sample.ms) / 1000,
      contexts: { trace: { op: "radar.client", trace_id, span_id,
        status: sample.outcome === "error" ? "internal_error" : sample.outcome } },
      spans,
    });
  };
}

const descriptions: Record<string, string> = {
  "radar.wait": "Before request",
  "radar.fetch": "Wait for response",
  "radar.process": "Process response",
  "radar.display": "Until next frame callback",
};

// The SDK can enrich events with user, device and request data after capture.
export function privateTransaction(event: {
  event_id?: string; transaction?: string; start_timestamp?: number; timestamp?: number;
  environment?: string; release?: string; contexts?: { trace?: Trace }; spans?: Phase[];
}) {
  const trace = event.contexts?.trace;
  if (trace?.op !== "radar.client" || !event.transaction?.match(/^(ios|android|web) \/ [a-z]+$/)) return null;
  const { event_id, transaction, start_timestamp, timestamp, environment, release } = event;
  const { op, trace_id, span_id, status } = trace;
  return {
    type: "transaction" as const, event_id, transaction, start_timestamp, timestamp, environment, release,
    contexts: { trace: { op, trace_id, span_id, status } },
    spans: event.spans?.filter(s => s.op && Object.hasOwn(descriptions, s.op)).map(s => ({
      op: s.op, description: descriptions[s.op!],
      trace_id, parent_span_id: span_id, span_id: s.span_id, data: {},
      start_timestamp: s.start_timestamp, timestamp: s.timestamp,
    })),
  };
}
