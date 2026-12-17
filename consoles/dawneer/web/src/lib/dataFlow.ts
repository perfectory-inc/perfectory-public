// What the 데이터 흐름 screen derives (root ADR-0188). The facts are the platform's: the pipeline
// graph's datasets and edges, and which AWS lane carries which edge (the job list's `aws_jobs`).
// This file only places the datasets in stages and says what makes each one in plain Korean. How a
// lane's runs stand is Dagster's own screen, never derived here.
import { minBy, orderBy, uniq } from "es-toolkit";

import type { AwsLane, PipelineGraph } from "../api/client";

/** The stages of the flow, left to right. */
export const STAGES = ["collect", "silver", "gold", "bake", "serve"] as const;
export type Stage = (typeof STAGES)[number];

export const STAGE_TEXT: Record<Stage, { title: string; sentence: string }> = {
  collect: { title: "① 자료 받기", sentence: "여기서 정부·공공기관 자료를 받아와요" },
  silver: { title: "② 정리하기", sentence: "받은 자료를 깔끔한 표로 정리해요" },
  gold: { title: "③ 합치기", sentence: "정리한 표를 합쳐서 쓰기 좋게 만들어요" },
  bake: { title: "④ 굽기", sentence: "지도와 화면에 바로 쓸 파일로 구워요" },
  serve: { title: "⑤ 서비스", sentence: "사람들이 보는 서비스로 내보내요" },
};

/** Serving surfaces a bake makes (the scheduler's `BAKED_SURFACE_KINDS`, job_specs.py). */
const BAKED_SURFACES = new Set(["tiles", "r2_baked_documents"]);

type RegistryNode = PipelineGraph["nodes"][number];
/** What a dataset's stage and kind are read from: a registry node, or a dataset a job names. */
type Kinded = { type?: string | undefined; surface_kind?: string | null | undefined };

/** The stage a dataset of the pipeline graph belongs to, by its kind. */
export function datasetStage(node: Kinded): Stage {
  switch (node.type) {
    case "source_group":
      return "collect";
    case "silver_table":
    case "reference_table":
    case "intelligence_table":
      return "silver";
    case "gold_table":
      return "gold";
    case "serving_surface":
      return BAKED_SURFACES.has(node.surface_kind ?? "") ? "bake" : "serve";
    default:
      return "serve";
  }
}

/** An icon and a plain word for what a dataset is. */
export function datasetKind(node: Kinded): { icon: string; word: string } {
  switch (node.type) {
    case "source_group":
      return { icon: "📥", word: "받은 원천 자료" };
    case "silver_table":
      return { icon: "🗂️", word: "정리된 표" };
    case "reference_table":
      return { icon: "📖", word: "기준 코드표" };
    case "intelligence_table":
      return { icon: "🔎", word: "문서에서 읽은 표" };
    case "gold_table":
      return { icon: "⭐", word: "합친 표" };
    case "serving_group":
      return { icon: "🌐", word: "서비스" };
    default:
      break;
  }
  switch (node.surface_kind) {
    case "tiles":
      return { icon: "🗺️", word: "지도 타일" };
    case "r2_baked_documents":
      return { icon: "📦", word: "구운 파일" };
    case "scheduler":
      return { icon: "⏰", word: "예약 실행기" };
    case "gateway":
    case "api":
      return { icon: "🚪", word: "들어오는 입구" };
    case "consumer_receiver":
      return { icon: "📬", word: "받는 곳" };
    case "missing_capability":
      return { icon: "🚧", word: "아직 만드는 중인 기능" };
    default:
      return { icon: "🌐", word: "서비스" };
  }
}

export interface FlowNode {
  id: string;
  title: string;
  stage: Stage;
  node: RegistryNode;
  /** The lanes whose edges lead into it, in job-list order. */
  writers: string[];
}

export interface FlowEdge {
  id: string;
  from: string;
  to: string;
  /** The lanes that carry it out, in job-list order; empty when no lane does. */
  lanes: string[];
}

export interface FlowView {
  nodes: FlowNode[];
  edges: FlowEdge[];
}

/**
 * The datasets and edges to draw. By default, the flow the lanes run: every pipeline-graph edge a
 * lane carries out and its two datasets. With `everything`, the whole pipeline graph, edges no lane
 * carries included. A dataset nothing in view leads into (where data enters) sits no later than the
 * earliest stage it feeds, so data enters from the left.
 */
export function flowView(graph: PipelineGraph, lanes: AwsLane[], everything = false): FlowView {
  const carriers = new Map<string, string[]>();
  for (const lane of lanes) {
    for (const edge of lane.pipeline_graph_edges) carriers.set(edge, [...(carriers.get(edge) ?? []), lane.lane_id]);
  }
  const registryNodes = new Map(graph.nodes.map((node) => [node.id, node]));
  const edges = (graph.edges ?? [])
    .filter((edge) => everything || carriers.has(edge.id))
    .filter((edge) => registryNodes.has(edge.from) && registryNodes.has(edge.to))
    .map((edge): FlowEdge => ({ id: edge.id, from: edge.from, to: edge.to, lanes: carriers.get(edge.id) ?? [] }));
  const shown = everything ? graph.nodes.map((node) => node.id) : uniq(edges.flatMap((edge) => [edge.from, edge.to]));
  const writers = new Map<string, string[]>();
  for (const edge of edges) writers.set(edge.to, uniq([...(writers.get(edge.to) ?? []), ...edge.lanes]));
  const own = (id: string) => datasetStage(registryNodes.get(id) ?? {});
  const entered = new Set(edges.map((edge) => edge.to));
  const nodes = shown.flatMap((id): FlowNode[] => {
    const node = registryNodes.get(id);
    if (!node) return [];
    const fed = edges.filter((edge) => edge.from === id).map((edge) => own(edge.to));
    const earliest = minBy([own(id), ...fed], (stage) => STAGES.indexOf(stage)) ?? own(id);
    return [
      {
        id,
        title: node.title ?? node.table_name ?? id,
        stage: entered.has(id) ? own(id) : earliest,
        node,
        writers: writers.get(id) ?? [],
      },
    ];
  });
  return {
    nodes: orderBy(nodes, [(node) => node.id], ["asc"]),
    edges: orderBy(edges, [(edge) => edge.id], ["asc"]),
  };
}

/** What makes a dataset or carries an edge, as a card or an arrow shows it. */
export type FlowStatus = "lane" | "manual" | "on_event" | "not_started" | "store" | "outside";

/** One icon and one word per state, so colour is never the only signal. */
export const STATUS_TEXT: Record<FlowStatus, { icon: string; word: string }> = {
  lane: { icon: "⟳", word: "레인이 만듦" },
  manual: { icon: "–", word: "자동 작업 없음" },
  on_event: { icon: "✋", word: "일이 생기면 사람이" },
  not_started: { icon: "·", word: "아직 안 만듦" },
  store: { icon: "▤", word: "저장소" },
  outside: { icon: "◇", word: "작업 대상 아님" },
};

/** The kinds a lane writes (root ADR-0234 §1): only these, and baked surfaces, can miss a lane. */
const LANE_WRITTEN_KINDS = new Set(["silver_table", "gold_table", "reference_table", "intelligence_table"]);

/**
 * What a dataset shows (root ADR-0234): a lane makes it; for a lakehouse dataset no lane writes,
 * why (`unscheduled`, Foundation's value), "자동 작업 없음" only when it says nothing or `needs_job`;
 * a Postgres serving group is a store and other surfaces and source groups are not lane steps.
 */
export function nodeStatus(node: FlowNode): FlowStatus {
  if (node.writers.length > 0) return "lane";
  const registry = node.node;
  if (LANE_WRITTEN_KINDS.has(registry.type ?? "")) {
    if (registry.unscheduled === "on_event") return "on_event";
    if (registry.unscheduled === "not_started") return "not_started";
    return "manual";
  }
  if (registry.type === "serving_surface" && BAKED_SURFACES.has(registry.surface_kind ?? "")) return "manual";
  return registry.type === "serving_group" ? "store" : "outside";
}

/** What an edge shows: carried by a lane, or by nothing automatic. */
export function edgeStatus(edge: FlowEdge): FlowStatus {
  return edge.lanes.length > 0 ? "lane" : "manual";
}

/** The pipeline graph's own status words for a node that is not a job step (`docs/catalog/pipeline-graph.v1.json`). */
export const REGISTRY_STATUS_LABEL: Record<string, string> = {
  implemented: "만들어 둠",
  partial: "일부만",
  waiting: "기다리는 중",
  planned: "계획",
  missing: "아직 없음",
  blocked: "막힘",
  manual_approval: "사람 승인 필요",
  disabled: "꺼 둠",
  collection_available: "받을 수 있음",
  schema_defined: "표 정의됨",
  unknown: "모름",
};

/** The line under a node no job writes: the registry's own status for a node that is not a job step. */
export function registryNote(node: RegistryNode, status: FlowStatus): string | null {
  if (status !== "outside" || !node.status) return null;
  return REGISTRY_STATUS_LABEL[node.status] ?? node.status;
}
