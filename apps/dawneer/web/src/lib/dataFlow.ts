// What the 데이터 흐름 screen says of a dataset. The facts are the platform's: the pipeline graph's datasets and edges, and
// which lane carries which edge. How a lane's runs stand is Dagster's own screen, never derived here.
import { orderBy, uniq } from "es-toolkit";

import type { AwsLane, PipelineGraph } from "../api/client";

/** The steps data goes through, first to last. */
export const STAGES = ["자료 받기", "정리하기", "합치기", "굽기", "서비스"] as const;
export type Stage = (typeof STAGES)[number];

type RegistryNode = PipelineGraph["nodes"][number];

export interface Dataset {
  id: string;
  title: string;
  /** The table's own name in the lakehouse. */
  table: string | null;
  about: string | null;
  stage: Stage;
  /** What it is, in a plain word. */
  kind: string;
  /** What makes it, or why nothing automatic does. */
  made: string;
  /** What it is made from, what is made from it, and the lanes that make it: ids. */
  from: string[];
  to: string[];
  lanes: string[];
}

const TABLES: Record<string, { stage: Stage; kind: string }> = {
  silver_table: { stage: "정리하기", kind: "정리된 표" },
  reference_table: { stage: "정리하기", kind: "기준 코드표" },
  intelligence_table: { stage: "정리하기", kind: "문서에서 읽은 표" },
  gold_table: { stage: "합치기", kind: "합친 표" },
};
const SURFACES: Record<string, { stage: Stage; kind: string }> = {
  tiles: { stage: "굽기", kind: "지도 타일" },
  r2_baked_documents: { stage: "굽기", kind: "구운 파일" },
  scheduler: { stage: "자료 받기", kind: "때맞춰 확인" },
  gateway: { stage: "서비스", kind: "들어오는 입구" },
  api: { stage: "서비스", kind: "들어오는 입구" },
  consumer_receiver: { stage: "서비스", kind: "받는 곳" },
  quality_gate: { stage: "서비스", kind: "품질 검사" },
};

/** The step a dataset belongs to and what it is, by its kind in the pipeline graph. */
export function placeOf(node: Pick<RegistryNode, "type" | "surface_kind">): { stage: Stage; kind: string } {
  if (node.type === "source_group") return { stage: "자료 받기", kind: "원천 자료" };
  if (node.type === "serving_group") return { stage: "서비스", kind: "서비스 저장소" };
  return TABLES[node.type ?? ""] ?? SURFACES[node.surface_kind ?? ""] ?? { stage: "서비스", kind: "서비스" };
}

const UNSCHEDULED: Record<string, string> = {
  on_event: "일이 생기면 사람이 함",
  not_started: "아직 안 만듦",
  replaced: "새 표로 바뀜",
};
/** The pipeline graph's own status words that say something is not simply there. */
const STATUS: Record<string, string> = {
  contract_only: "아직 안 만듦",
  partial: "일부만 만듦",
  waiting: "기다리는 중",
  planned: "계획",
  missing: "아직 안 만듦",
  blocked: "막힘",
  manual_approval: "사람이 승인해야 함",
  disabled: "꺼 둠",
};

/** What makes a dataset. "자동 작업 없음" only for one that should have a lane; a store or an entrance is not a lane's to make. */
export function madeBy(node: RegistryNode, lanes: readonly string[]): string {
  if (lanes.length > 0) return "자동 작업";
  const said = UNSCHEDULED[node.unscheduled ?? ""] ?? STATUS[node.status ?? ""];
  if (said) return said;
  return node.type !== undefined && (node.type in TABLES || placeOf(node).stage === "굽기") ? "자동 작업 없음" : "해당 없음";
}

/** Every dataset of the pipeline graph, in the order data goes through the steps and then by name. */
export function datasetsOf(graph: PipelineGraph, lanes: AwsLane[]): Dataset[] {
  const known = new Set(graph.nodes.map((node) => node.id));
  const edges = (graph.edges ?? []).filter((edge) => known.has(edge.from) && known.has(edge.to) && edge.from !== edge.to);
  const all = graph.nodes.map((node): Dataset => {
    const into = edges.filter((edge) => edge.to === node.id);
    const makers = lanes.filter((lane) => into.some((edge) => lane.pipeline_graph_edges.includes(edge.id))).map((lane) => lane.lane_id);
    return {
      id: node.id,
      title: node.title ?? node.table_name ?? node.id,
      table: node.table_name ?? null,
      about: node.description ?? null,
      ...placeOf(node),
      made: madeBy(node, makers),
      from: uniq(into.map((edge) => edge.from)),
      to: uniq(edges.filter((edge) => edge.from === node.id).map((edge) => edge.to)),
      lanes: makers,
    };
  });
  return orderBy(all, [(one) => STAGES.indexOf(one.stage), (one) => one.title], ["asc", "asc"]);
}

/** The datasets whose names or explanation hold every word. */
export function findDatasets(all: Dataset[], words: string): Dataset[] {
  const asked = words.toLowerCase().split(/\s+/).filter(Boolean);
  return all.filter((one) => {
    const text = [one.title, one.table, one.id, one.about].join("\n").toLowerCase();
    return asked.every((word) => text.includes(word));
  });
}

/** What a lane reads and what it makes. */
export function laneWork(graph: PipelineGraph, all: Dataset[], lane: AwsLane): { reads: Dataset[]; makes: Dataset[] } {
  const carried = (graph.edges ?? []).filter((edge) => lane.pipeline_graph_edges.includes(edge.id));
  const makes = new Set(carried.map((edge) => edge.to));
  const reads = new Set(carried.map((edge) => edge.from));
  return { reads: all.filter((one) => reads.has(one.id) && !makes.has(one.id)), makes: all.filter((one) => makes.has(one.id)) };
}
