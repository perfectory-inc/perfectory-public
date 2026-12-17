// What the 수집·적재 기록 tab derives from the pipeline graph's live overlay (root ADR-0165). The facts
// are the platform's; this file only orders them and says the codes in Korean. A lane's runs are
// Dagster's own screen.
import type { PipelineGraph } from "../api/client";

/** The pipeline graph's runtime status codes (Foundation `pipeline_graph.rs`). */
export const PIPELINE_STATUS_LABEL: Record<string, string> = {
  healthy: "정상",
  stale: "주의",
  failed: "실패",
  running: "실행 중",
  unknown: "모름",
};

/** What a runtime binding of the pipeline graph observes. */
export const BINDING_KIND_LABEL: Record<string, string> = {
  ingestion_source: "원천 수집",
  lakehouse_contract: "레이크하우스 적재",
  outbox_scope: "이벤트 발행",
};

export type Tone = "bad" | "warn" | "ok" | "idle";

export interface FreshnessRow {
  nodeId: string;
  title: string;
  kinds: string[];
  status: string;
  /** When the observed run finished or the batch was recorded, ISO-8601; null when not stated. */
  observedAt: string | null;
  reason: string;
}

function isoFromUnixSeconds(value: unknown): string | null {
  return typeof value === "number" && Number.isFinite(value) ? new Date(value * 1000).toISOString() : null;
}

const STATUS_RANK: Record<string, number> = { failed: 0, stale: 1, unknown: 2, running: 3, healthy: 4 };

/**
 * Every node of the pipeline graph that names a runtime binding, with what Foundation's live check
 * observed for it. A bound node the check found nothing for is listed as `unknown`, so a source
 * that never reported cannot drop out of sight. Worst first, then by name.
 */
export function freshnessRows(graph: PipelineGraph): FreshnessRow[] {
  const runtime = graph.runtime?.nodes ?? {};
  const rows = graph.nodes
    .filter((node) => (node.runtime_bindings ?? []).length > 0)
    .map((node): FreshnessRow => {
      const observed = runtime[node.id];
      const facts = observed?.observed ?? {};
      return {
        nodeId: node.id,
        title: node.title ?? node.table_name ?? node.id,
        kinds: [...new Set((node.runtime_bindings ?? []).map((binding) => binding.kind))],
        status: observed?.status ?? "unknown",
        observedAt: isoFromUnixSeconds(facts.finished_at_unix_seconds ?? facts.recorded_at_unix_seconds),
        reason: observed?.reason ?? "실시간 확인이 이 항목의 기록을 찾지 못했습니다",
      };
    });
  return rows.sort(
    (a, b) => (STATUS_RANK[a.status] ?? 2) - (STATUS_RANK[b.status] ?? 2) || a.title.localeCompare(b.title),
  );
}
