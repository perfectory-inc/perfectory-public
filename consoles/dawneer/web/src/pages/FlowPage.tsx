// 데이터 흐름 (root ADR-0188): one screen for where the data is and which AWS lane makes it. It
// replaces the 운영 현황 and 데이터 카탈로그 menus; a lane's runs, logs and checks are Dagster's own
// screen (root ADR-0609 §1), never copied here.
import { useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import type { DawneerClient } from "../api/client";
import { CatalogSearch } from "../components/CatalogSearch";
import { FlowDetails, type Selection } from "../components/FlowDetails";
import { FlowGraph } from "../components/FlowGraph";
import { Freshness, Loading, usePipelineGraph } from "../components/OperationsTables";
import { flowView } from "../lib/dataFlow";
import { FLOW_TABS, type FlowFocus, type FlowTab } from "../lib/routes";

/** What a link's focus opens: a lane's panel, or a dataset's — turning on every connection when the plain view hides it.
 * Nothing for a dataset the map does not have. */
export function focusTarget(
  focus: FlowFocus,
  shown: ReadonlySet<string>,
  known: ReadonlySet<string>,
): { selection: Selection; everything: boolean } | null {
  if (focus.kind === "lane") return { selection: { kind: "lane", id: focus.id }, everything: false };
  if (!known.has(focus.id)) return null;
  return { selection: { kind: "dataset", id: focus.id }, everything: !shown.has(focus.id) };
}

export function FlowPage({ client, tab, focus }: { client: DawneerClient; tab: FlowTab; focus: FlowFocus | null }) {
  const lanes = useQuery({ queryKey: ["lanes"], queryFn: () => client.lanes(), staleTime: 300_000 });
  const graph = usePipelineGraph(client);
  const [everything, setEverything] = useState(false);
  const [selection, setSelection] = useState<Selection | null>(null);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setSelection(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const laneList = useMemo(() => lanes.data?.lanes ?? [], [lanes.data]);
  const view = useMemo(() => (graph.data ? flowView(graph.data, laneList, everything) : null), [graph.data, laneList, everything]);
  const selectDataset = useCallback((id: string) => setSelection({ kind: "dataset", id }), []);
  const shownNodes = useMemo(() => new Set(view?.nodes.map((candidate) => candidate.id) ?? []), [view]);

  // A link opens its panel once, when the map is known.
  const applied = useRef<string | null>(null);
  const focusKey = focus ? `${focus.kind}:${focus.id}` : null;
  useEffect(() => {
    if (!focus || !graph.data || !lanes.data || !view || applied.current === focusKey) return;
    applied.current = focusKey;
    const target = focusTarget(focus, shownNodes, new Set(graph.data.nodes.map((candidate) => candidate.id)));
    if (!target) return;
    if (target.everything) setEverything(true);
    setSelection(target.selection);
  }, [focus, focusKey, graph.data, lanes.data, view, shownNodes]);

  const loading = Loading({ what: "레인 목록", query: lanes }) ?? Loading({ what: "파이프라인 지도", query: graph });
  const node = selection?.kind === "dataset" ? (view?.nodes.find((candidate) => candidate.id === selection.id) ?? null) : null;

  return (
    <section>
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-2xl font-bold">데이터 흐름</h1>
          <p className="mt-1 text-sm text-slate-600">
            정부 자료를 받아서 정리하고, 합치고, 구워서 서비스에 내보내기까지. 칸을 누르면 자세히 볼 수 있어요. 실행 기록은 Dagster 화면에서 봅니다.
          </p>
        </div>
        <label className="flex items-center gap-2 text-sm text-slate-700">
          <input type="checkbox" checked={everything} onChange={(event) => setEverything(event.target.checked)} />
          레인이 없는 연결까지 모두 보기
        </label>
      </div>

      <div className={`mt-4 grid gap-4 ${selection ? "lg:grid-cols-[minmax(0,1fr)_26rem]" : ""}`}>
        <div className="min-w-0">{loading ?? (view ? <FlowGraph view={view} selected={node?.id ?? null} onSelect={selectDataset} /> : null)}</div>
        {selection ? (
          <FlowDetails
            key={`${selection.kind}-${selection.id}`}
            client={client}
            selection={selection}
            node={node}
            lanes={laneList}
            onClose={() => setSelection(null)}
          />
        ) : null}
      </div>

      <nav className="mt-8 flex flex-wrap gap-1 border-b border-slate-200" aria-label="자세히">
        {FLOW_TABS.map((item) => (
          <a
            key={item.id}
            href={`#/flow/${item.id}`}
            aria-current={item.id === tab ? "page" : undefined}
            className={`rounded-t-lg px-4 py-2 text-sm ${item.id === tab ? "border border-b-white border-slate-200 bg-white font-semibold text-slate-900" : "text-slate-600 hover:text-slate-900"}`}
          >
            {item.label}
          </a>
        ))}
      </nav>
      <div className="mt-4">{tab === "freshness" ? <Freshness client={client} /> : <CatalogSearch client={client} />}</div>
    </section>
  );
}
