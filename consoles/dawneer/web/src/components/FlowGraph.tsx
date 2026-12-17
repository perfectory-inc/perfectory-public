// The 데이터 흐름 graph (root ADR-0188): the datasets of the pipeline graph as cards in stage
// columns, left to right, and the AWS lanes as the arrows between them. A lane's runs are Dagster's
// own screen. What is drawn where is derived in `lib/dataFlow.ts` and `lib/flowLayout.ts`; this
// only renders it.
import "@xyflow/react/dist/style.css";

import { useQuery } from "@tanstack/react-query";
import { Background, Controls, Handle, MarkerType, Position, ReactFlow, type Edge, type Node, type NodeProps } from "@xyflow/react";
import { useMemo, useRef } from "react";

import { datasetKind, edgeStatus, nodeStatus, registryNote, STAGE_TEXT, STATUS_TEXT, type FlowStatus, type FlowView, type Stage } from "../lib/dataFlow";
import { layoutFlow, NODE_HEIGHT, NODE_WIDTH, startViewport } from "../lib/flowLayout";

/** Colour per state; every state also has its own icon and word (`STATUS_TEXT`). */
export const STATUS_CLASS: Record<FlowStatus, { card: string; pill: string; stroke: string }> = {
  lane: { card: "border-emerald-400", pill: "bg-emerald-100 text-emerald-800", stroke: "#10b981" },
  manual: { card: "border-slate-200", pill: "bg-slate-50 text-slate-500", stroke: "#cbd5e1" },
  on_event: { card: "border-slate-300", pill: "bg-slate-100 text-slate-700", stroke: "#94a3b8" },
  not_started: { card: "border-slate-200 border-dashed", pill: "bg-slate-50 text-slate-500", stroke: "#cbd5e1" },
  store: { card: "border-slate-200 bg-slate-50", pill: "bg-slate-100 text-slate-600", stroke: "#cbd5e1" },
  outside: { card: "border-slate-200 bg-slate-50", pill: "bg-slate-100 text-slate-600", stroke: "#cbd5e1" },
};

export function StatusPill({ status }: { status: FlowStatus }) {
  const text = STATUS_TEXT[status];
  return (
    <span className={`inline-flex items-center gap-1 whitespace-nowrap rounded px-1.5 py-0.5 text-xs font-semibold ${STATUS_CLASS[status].pill}`}>
      <span aria-hidden>{text.icon}</span>
      {text.word}
    </span>
  );
}

type DatasetData = {
  title: string;
  icon: string;
  kindWord: string;
  status: FlowStatus;
  note: string | null;
  selected: boolean;
};
type StageData = { stage: Stage; height: number };

function DatasetCard({ data }: NodeProps<Node<DatasetData, "dataset">>) {
  const tone = STATUS_CLASS[data.status];
  return (
    <>
      <Handle type="target" position={Position.Left} className="!border-0 !bg-slate-300" />
      <button
        type="button"
        aria-label={`${data.title}, ${data.kindWord}, ${STATUS_TEXT[data.status].word}${data.note ? `, ${data.note}` : ""}`}
        aria-pressed={data.selected}
        className={`flex h-full w-full flex-col gap-1 rounded-xl border-2 bg-white px-3 py-2 text-left shadow-sm outline-none hover:shadow-md focus-visible:ring-4 focus-visible:ring-slate-400 ${tone.card} ${data.selected ? "ring-4 ring-slate-800" : ""}`}
        style={{ width: NODE_WIDTH, height: NODE_HEIGHT }}
      >
        <span className="flex items-start gap-2">
          <span aria-hidden className="text-xl leading-6">
            {data.icon}
          </span>
          <span className="min-w-0">
            <span className="line-clamp-2 text-sm font-semibold leading-5 text-slate-900">{data.title}</span>
            <span className="block text-[11px] text-slate-500">{data.kindWord}</span>
          </span>
        </span>
        <span className="mt-auto flex items-center gap-2">
          <StatusPill status={data.status} />
          {data.note ? <span className="truncate text-xs text-slate-600">{data.note}</span> : null}
        </span>
      </button>
      <Handle type="source" position={Position.Right} className="!border-0 !bg-slate-300" />
    </>
  );
}

function StageColumn({ data }: NodeProps<Node<StageData, "stage">>) {
  const text = STAGE_TEXT[data.stage];
  return (
    <div className="h-full rounded-2xl bg-slate-100/70 px-4 pt-3" style={{ height: data.height }}>
      <div className="text-lg font-bold text-slate-800">{text.title}</div>
      <div className="text-sm text-slate-600">{text.sentence}</div>
    </div>
  );
}

const NODE_TYPES = { dataset: DatasetCard, stage: StageColumn };
/** The room above the topmost card for a stage's heading and sentence. */
const HEADING = 72;
const PAD = 16;

export function FlowGraph({ view, selected, onSelect }: { view: FlowView; selected: string | null; onSelect: (nodeId: string) => void }) {
  // The layout depends only on which datasets and edges there are.
  const shape = useMemo(
    () => JSON.stringify([view.nodes.map((node) => [node.id, node.stage]), view.edges.map((edge) => [edge.id, edge.from, edge.to])]),
    [view],
  );
  const layout = useQuery({ queryKey: ["flow-layout", shape], queryFn: () => layoutFlow(view), staleTime: Infinity });

  const drawn = useMemo(() => {
    if (!layout.data) return null;
    const { positions, bands, top } = layout.data;
    const bottom = Math.max(top, ...[...positions.values()].map((at) => at.y)) + NODE_HEIGHT;
    const height = bottom - top + HEADING + 2 * PAD;
    const stages: Node[] = bands.map((band) => ({
      id: `stage-${band.stage}`,
      type: "stage",
      position: { x: band.x - PAD, y: top - HEADING - PAD },
      data: { stage: band.stage, height },
      // Under the cards and transparent to the pointer, so a drag on a column still pans.
      style: { width: band.width + 2 * PAD, height, pointerEvents: "none" },
      draggable: false,
      selectable: false,
      focusable: false,
      zIndex: -1,
    }));
    const datasets: Node[] = view.nodes.map((node) => {
      const status = nodeStatus(node);
      const kind = datasetKind(node.node);
      return {
        id: node.id,
        type: "dataset",
        position: positions.get(node.id) ?? { x: 0, y: 0 },
        data: {
          title: node.title,
          icon: kind.icon,
          kindWord: kind.word,
          status,
          note: registryNote(node.node, status),
          selected: selected === node.id,
        } satisfies DatasetData,
        draggable: false,
        focusable: false,
        style: { width: NODE_WIDTH, height: NODE_HEIGHT },
      };
    });
    const edges: Edge[] = view.edges.map((edge) => {
      const status = edgeStatus(edge);
      const stroke = STATUS_CLASS[status].stroke;
      return {
        id: edge.id,
        source: edge.from,
        target: edge.to,
        type: "smoothstep",
        markerEnd: { type: MarkerType.ArrowClosed, color: stroke },
        style: { stroke, strokeWidth: 1.5, ...(status === "manual" ? { strokeDasharray: "4 4" } : {}) },
      };
    });
    const left = Math.min(...bands.map((band) => band.x)) - PAD;
    const right = Math.max(...bands.map((band) => band.x + band.width)) + PAD;
    return { nodes: [...stages, ...datasets], edges, bounds: { x: left, y: top - HEADING - PAD, width: right - left } };
  }, [layout.data, view, selected]);

  const frame = useRef<HTMLDivElement>(null);
  if (layout.isError) return <p className="text-sm text-red-700">그림을 그리지 못했습니다: {layout.error.message}</p>;
  if (!drawn) return <p className="p-6 text-sm text-slate-500">그림을 그리는 중…</p>;
  return (
    <div ref={frame} className="h-[min(78vh,860px)] min-h-[420px] rounded-xl border border-slate-200 bg-white" aria-label="데이터 흐름 지도">
      <ReactFlow
        nodes={drawn.nodes}
        edges={drawn.edges}
        nodeTypes={NODE_TYPES}
        onInit={(instance) => void instance.setViewport(startViewport(drawn.bounds, frame.current?.clientWidth ?? 1200))}
        // A click on a card, or Enter/Space on its button (whose click bubbles here), opens it.
        onNodeClick={(_, clicked) => {
          if (clicked.type === "dataset") onSelect(clicked.id);
        }}
        minZoom={0.15}
        nodesDraggable={false}
        nodesConnectable={false}
        elementsSelectable={false}
      >
        <Background gap={24} color="#e2e8f0" />
        <Controls showInteractive={false} />
      </ReactFlow>
    </div>
  );
}
