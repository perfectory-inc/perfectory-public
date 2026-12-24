// The tables of the 데이터 흐름 screen's 자세히 tabs: collection freshness from the pipeline graph's
// live overlay. A lane's runs and checks are Dagster's own screen.
import { formatAgo } from "@perfectory/korean";
import { useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";

import type { DawneerClient } from "../api/client";
import { label } from "../lib/catalogLabels";
import { BINDING_KIND_LABEL, freshnessRows, PIPELINE_STATUS_LABEL, type Tone } from "../lib/operations";

export const TONE_CLASS: Record<Tone, string> = {
  bad: "bg-red-100 text-red-800",
  warn: "bg-amber-100 text-amber-800",
  ok: "bg-emerald-100 text-emerald-800",
  idle: "bg-slate-100 text-slate-600",
};

const PIPELINE_TONE: Record<string, Tone> = { failed: "bad", stale: "warn", unknown: "warn", running: "ok", healthy: "ok" };

export function Badge({ tone, children }: { tone: Tone; children: ReactNode }) {
  return <span className={`inline-block whitespace-nowrap rounded px-2 py-0.5 text-xs font-medium ${TONE_CLASS[tone]}`}>{children}</span>;
}

export function When({ iso }: { iso: string | null | undefined }) {
  if (!iso) return <span className="text-slate-400">—</span>;
  return (
    <span title={iso}>
      {new Date(iso).toLocaleString("ko-KR")} <span className="text-slate-500">({formatAgo(iso)})</span>
    </span>
  );
}

const TH = "px-3 py-2 text-left font-medium";
const TD = "px-3 py-2 align-top";

export function Loading({ what, query }: { what: string; query: { isPending: boolean; isError: boolean; error: Error | null } }) {
  if (query.isPending) return <p className="text-sm text-slate-500">불러오는 중…</p>;
  if (query.isError) return <p className="text-sm text-red-700">{what}을(를) 읽지 못했습니다: {query.error?.message}</p>;
  return null;
}

export function usePipelineGraph(client: DawneerClient) {
  return useQuery({ queryKey: ["pipeline-graph"], queryFn: () => client.pipelineGraph(), refetchInterval: 60_000 });
}

export function Freshness({ client }: { client: DawneerClient }) {
  const graph = usePipelineGraph(client);
  const loading = Loading({ what: "수집·적재 기록", query: graph });
  if (loading || !graph.data) return loading;
  const rows = freshnessRows(graph.data);
  return (
    <>
      {graph.data.runtime?.database_ready === false ? (
        <p className="mb-3 rounded border border-amber-200 bg-amber-50 px-3 py-2 text-sm text-amber-800">
          Foundation 이 기록 DB 에 닿지 못해 아래 상태를 확인하지 못했습니다.
        </p>
      ) : null}
      <div className="overflow-x-auto rounded-lg border border-slate-200 bg-white">
        <table className="w-full text-sm">
          <thead className="bg-slate-50 text-slate-600">
            <tr>
              <th className={TH}>데이터</th>
              <th className={TH}>구분</th>
              <th className={TH}>상태</th>
              <th className={TH}>마지막 기록</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.nodeId} className="border-t border-slate-100">
                <td className={TD}>
                  <div className="text-sm text-slate-900">{row.title}</div>
                  <div className="font-mono text-xs text-slate-400">{row.nodeId}</div>
                </td>
                <td className={`${TD} text-xs`}>{row.kinds.map((kind) => label(BINDING_KIND_LABEL, kind)).join(", ")}</td>
                <td className={TD}>
                  <span title={row.reason}>
                    <Badge tone={PIPELINE_TONE[row.status] ?? "warn"}>{label(PIPELINE_STATUS_LABEL, row.status)}</Badge>
                  </span>
                </td>
                <td className={`${TD} text-xs`}>
                  <When iso={row.observedAt} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}
