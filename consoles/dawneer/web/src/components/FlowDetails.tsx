// The side panel of the 데이터 흐름 screen (root ADR-0188): what a dataset is, the AWS lanes that make
// it with a run-now each, and its catalog entry with columns and lineage. A lane's runs, logs and
// checks are Dagster's own screen, never copied here.
import { useEffect, useRef, useState } from "react";

import type { AwsLane, CatalogEntity, DawneerClient } from "../api/client";
import { datasetKind, type FlowNode } from "../lib/dataFlow";
import { EntityView } from "./CatalogSearch";
import { RunNow } from "./RunNow";

export type Selection = { kind: "dataset"; id: string } | { kind: "lane"; id: string };

function LaneCard({ client, lane }: { client: DawneerClient; lane: AwsLane }) {
  return (
    <li className="rounded-lg border border-slate-200 p-3">
      <div className="font-mono text-sm font-semibold text-slate-900">{lane.lane_id}</div>
      <p className="mt-1 text-xs text-slate-600">{lane.description}</p>
      <div className="mt-2">
        <RunNow client={client} laneId={lane.lane_id} />
      </div>
    </li>
  );
}

export function FlowDetails({
  client,
  selection,
  node,
  lanes,
  onClose,
}: {
  client: DawneerClient;
  selection: Selection;
  node: FlowNode | null;
  lanes: AwsLane[];
  onClose: () => void;
}) {
  // Opened from the graph or a link, the panel takes the keyboard focus.
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  const [catalogUrnShown, setCatalogUrnShown] = useState<string | null>(null);
  const byId = new Map(lanes.map((lane) => [lane.lane_id, lane]));
  const makers = selection.kind === "lane" ? [selection.id] : (node?.writers ?? []);
  const kind = node ? datasetKind(node.node) : null;
  const shown = catalogUrnShown ?? node?.id ?? null;

  return (
    <aside className="flex max-h-[calc(100vh-8rem)] flex-col overflow-y-auto rounded-xl border border-slate-200 bg-white p-4" aria-label="자세히">
      <div className="flex items-start justify-between gap-2">
        <div>
          {node && kind ? (
            <>
              <p className="text-xs text-slate-500">
                <span aria-hidden>{kind.icon}</span> {kind.word}
              </p>
              <h2 ref={heading} tabIndex={-1} className="text-lg font-semibold text-slate-900 outline-none">
                {node.title}
              </h2>
              <p className="font-mono text-xs text-slate-400">{node.node.table_name ?? node.id}</p>
            </>
          ) : (
            <h2 ref={heading} tabIndex={-1} className="font-mono text-lg font-semibold text-slate-900 outline-none">
              {selection.id}
            </h2>
          )}
        </div>
        <button type="button" onClick={onClose} className="rounded border border-slate-300 px-2 py-0.5 text-sm hover:bg-slate-100" aria-label="닫기">
          ✕
        </button>
      </div>
      {node?.node.description ? <p className="mt-2 text-sm text-slate-700">{node.node.description}</p> : null}

      <h3 className="mt-4 text-sm font-semibold">{selection.kind === "lane" ? "레인" : "이 데이터를 만드는 레인"}</h3>
      {makers.length === 0 ? (
        <p className="text-sm text-slate-500">레인이 만들지 않습니다(사람이나 다른 시스템이 넣어요).</p>
      ) : (
        <ul className="mt-2 space-y-2">
          {makers.flatMap((laneId) => {
            const lane = byId.get(laneId);
            return lane ? [<LaneCard key={laneId} client={client} lane={lane} />] : [];
          })}
        </ul>
      )}

      {node ? (
        <>
          <h3 className="mt-4 text-sm font-semibold">데이터 카탈로그</h3>
          {shown ? (
            <div className="mt-2">
              <EntityView client={client} urn={shown} onSelect={(entity: CatalogEntity) => setCatalogUrnShown(entity.urn)} compact />
            </div>
          ) : null}
        </>
      ) : null}
    </aside>
  );
}
