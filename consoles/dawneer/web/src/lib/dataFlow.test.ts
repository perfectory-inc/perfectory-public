import { describe, expect, it } from "vitest";

import type { AwsLane, PipelineGraph } from "../api/client";
import { datasetStage, edgeStatus, flowView, nodeStatus, registryNote, type FlowNode } from "./dataFlow";

// A small synthetic pipeline shaped like the real one: a scheduler feeds a source, a sweep's source
// feeds two Silver tables, both feed a Gold panel, which a bake turns into served files. One edge,
// from Gold to a dashboard, is carried by no lane.
const graph: PipelineGraph = {
  nodes: [
    { id: "scheduler", type: "serving_surface", surface_kind: "scheduler", title: "예약 실행기" },
    { id: "source", type: "source_group", title: "원천 파일" },
    { id: "silver-a", type: "silver_table", title: "실버 가", table_name: "silver.a" },
    { id: "silver-b", type: "silver_table", title: "실버 나", table_name: "silver.b" },
    { id: "gold", type: "gold_table", title: "패널", table_name: "gold.panel" },
    { id: "files", type: "serving_surface", surface_kind: "r2_baked_documents", title: "구운 문서" },
    { id: "dashboard", type: "serving_surface", surface_kind: "dashboard_panel", title: "대시보드" },
    { id: "lonely", type: "silver_table", title: "외톨이" },
  ],
  edges: [
    { id: "e-scheduler-source", from: "scheduler", to: "source" },
    { id: "e-source-a", from: "source", to: "silver-a" },
    { id: "e-source-b", from: "source", to: "silver-b" },
    { id: "e-a-gold", from: "silver-a", to: "gold" },
    { id: "e-b-gold", from: "silver-b", to: "gold" },
    { id: "e-gold-files", from: "gold", to: "files" },
    { id: "e-gold-dashboard", from: "gold", to: "dashboard" },
  ],
};

function lane(id: string, edges: string[]): AwsLane {
  return { lane_id: id, description: "a synthetic lane", pipeline_graph_edges: edges };
}

const lanes = [
  lane("sweep", ["e-scheduler-source"]),
  lane("load_a", ["e-source-a"]),
  lane("load_b", ["e-source-b"]),
  lane("rebuild", ["e-a-gold", "e-b-gold"]),
  lane("bake", ["e-gold-files"]),
];

describe("the flow view", () => {
  it("shows the edges the lanes carry and their datasets, each in its stage", () => {
    const view = flowView(graph, lanes);
    expect(view.nodes.map((node) => [node.id, node.stage])).toEqual([
      ["files", "bake"],
      ["gold", "gold"],
      // Where data enters sits no later than the earliest stage it feeds.
      ["scheduler", "collect"],
      ["silver-a", "silver"],
      ["silver-b", "silver"],
      ["source", "collect"],
    ]);
    expect(view.edges.find((edge) => edge.id === "e-a-gold")?.lanes).toEqual(["rebuild"]);
    expect(view.edges.some((edge) => edge.id === "e-gold-dashboard")).toBe(false);
    expect(view.nodes.find((node) => node.id === "gold")?.writers).toEqual(["rebuild"]);
  });

  it("shows the whole pipeline graph on request, with edges no lane carries", () => {
    const view = flowView(graph, lanes, true);
    expect(view.nodes.map((node) => node.id)).toContain("lonely");
    expect(view.edges.find((edge) => edge.id === "e-gold-dashboard")).toMatchObject({ lanes: [] });
    expect(view.nodes.find((node) => node.id === "dashboard")?.stage).toBe("serve");
  });

  it("is the same whatever order the lanes and the graph arrive in", () => {
    const reversed = { nodes: [...graph.nodes].reverse(), edges: [...(graph.edges ?? [])].reverse() };
    expect(flowView(reversed, [...lanes].reverse(), true).nodes.map((node) => node.id)).toEqual(
      flowView(graph, lanes, true).nodes.map((node) => node.id),
    );
  });

  it("places datasets by kind, a baked serving surface before an unbaked one", () => {
    expect(datasetStage({ type: "reference_table" })).toBe("silver");
    expect(datasetStage({ type: "intelligence_table" })).toBe("silver");
    expect(datasetStage({ type: "serving_surface", surface_kind: "tiles" })).toBe("bake");
    expect(datasetStage({ type: "serving_surface", surface_kind: "consumer_receiver" })).toBe("serve");
    expect(datasetStage({ type: "serving_group" })).toBe("serve");
  });
});

describe("what a dataset and an edge show", () => {
  const view = flowView(graph, lanes, true);
  const node = (id: string): FlowNode => {
    const found = view.nodes.find((candidate) => candidate.id === id);
    if (!found) throw new Error(`no ${id} in view`);
    return found;
  };
  const bare = (registry: PipelineGraph["nodes"][number]): FlowNode => ({ id: registry.id, title: registry.id, stage: "silver", node: registry, writers: [] });

  it("shows a lane for a dataset a lane writes", () => {
    expect(nodeStatus(node("silver-a"))).toBe("lane");
    expect(nodeStatus(node("scheduler"))).toBe("outside");
  });

  it("says no automatic job only for a dataset that should have one (root ADR-0234)", () => {
    const shown = (registry: PipelineGraph["nodes"][number]) => nodeStatus(bare(registry));
    expect(shown({ id: "s", type: "silver_table" })).toBe("manual");
    expect(shown({ id: "s", type: "silver_table", unscheduled: "needs_job" })).toBe("manual");
    expect(shown({ id: "s", type: "silver_table", unscheduled: "on_event" })).toBe("on_event");
    expect(shown({ id: "g", type: "gold_table", unscheduled: "not_started" })).toBe("not_started");
    expect(shown({ id: "f", type: "serving_surface", surface_kind: "tiles" })).toBe("manual");
    expect(shown({ id: "p", type: "serving_group" })).toBe("store");
    const plan = { id: "d", type: "serving_surface", surface_kind: "dashboard_panel", status: "planned" };
    expect(shown(plan)).toBe("outside");
    expect(registryNote(plan, "outside")).toBe("계획");
    expect(shown({ id: "o", type: "source_group" })).toBe("outside");
  });

  it("shows a lane for an edge a lane carries, and none for one no lane does", () => {
    const edge = (id: string) => view.edges.find((candidate) => candidate.id === id);
    const carried = edge("e-source-a");
    const bareEdge = edge("e-gold-dashboard");
    expect(carried && edgeStatus(carried)).toBe("lane");
    expect(bareEdge && edgeStatus(bareEdge)).toBe("manual");
  });
});
