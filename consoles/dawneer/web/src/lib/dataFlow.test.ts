import { describe, expect, it } from "vitest";

import type { AwsLane, PipelineGraph } from "../api/client";
import { datasetsOf, findDatasets, laneWork, madeBy, placeOf } from "./dataFlow";

// A small synthetic pipeline: a source feeds two Silver tables, both feed a Gold table, which a bake turns into served
// files. One edge, from Gold to a panel, is carried by no lane.
const graph: PipelineGraph = {
  nodes: [
    { id: "files", type: "serving_surface", surface_kind: "r2_baked_documents", title: "구운 문서" },
    { id: "gold", type: "gold_table", title: "합친 보기", table_name: "gold.sample" },
    { id: "silver-b", type: "silver_table", title: "나 보기", table_name: "silver.b", description: "보기 원천을 쌓는다" },
    { id: "silver-a", type: "silver_table", title: "가 보기", table_name: "silver.a" },
    { id: "panel", type: "serving_surface", surface_kind: "panel", title: "보기 화면" },
    { id: "source", type: "source_group", title: "보기 원천" },
  ],
  edges: [
    { id: "e-source-a", from: "source", to: "silver-a" },
    { id: "e-source-b", from: "source", to: "silver-b" },
    { id: "e-a-gold", from: "silver-a", to: "gold" },
    { id: "e-a-gold-again", from: "silver-a", to: "gold" },
    { id: "e-b-gold", from: "silver-b", to: "gold" },
    { id: "e-gold-files", from: "gold", to: "files" },
    { id: "e-gold-panel", from: "gold", to: "panel" },
    { id: "e-gone", from: "gold", to: "not-a-node" },
  ],
};
const lane = (lane_id: string, pipeline_graph_edges: string[]): AwsLane => ({ lane_id, description: "", pipeline_graph_edges });
const load = lane("load", ["e-source-a", "e-source-b"]);
const lanes = [load, lane("rebuild", ["e-a-gold", "e-b-gold"]), lane("bake", ["e-gold-files"])];
const all = datasetsOf(graph, lanes);
const ids = (some: { id: string }[]) => some.map((one) => one.id);

describe("the datasets", () => {
  it("stand in the order data goes through the steps, then by name", () => {
    expect(ids(all)).toEqual(["source", "silver-a", "silver-b", "gold", "files", "panel"]);
    expect(ids(datasetsOf({ nodes: [...graph.nodes].reverse(), edges: graph.edges ?? [] }, lanes))).toEqual(ids(all));
  });

  it("say what they are made from, by which lanes, and what is made from them, each once", () => {
    expect(all.find((one) => one.id === "gold")).toMatchObject({
      from: ["silver-a", "silver-b"],
      to: ["files", "panel"],
      lanes: ["rebuild"],
      made: "자동 작업",
    });
    // No lane carries the edge into it.
    expect(all.find((one) => one.id === "panel")).toMatchObject({ from: ["gold"], lanes: [], made: "해당 없음" });
  });

  it("are found by every word of a name, a table name or the explanation", () => {
    expect(ids(findDatasets(all, "SILVER. 보기"))).toEqual(["silver-a", "silver-b"]);
    expect(ids(findDatasets(all, "쌓는다"))).toEqual(["silver-b"]);
    expect(findDatasets(all, "  ")).toHaveLength(all.length);
  });

  it("baked surfaces come before the services that serve them", () => {
    expect(placeOf({ type: "serving_surface", surface_kind: "tiles" }).stage).toBe("파일 만들기");
    expect(placeOf({ type: "serving_surface", surface_kind: "gateway" }).stage).toBe("서비스");
    expect(placeOf({ type: "serving_group" }).stage).toBe("서비스");
    expect(placeOf({ type: "reference_table" }).stage).toBe("정리하기");
  });
});

describe("what makes a dataset", () => {
  it("says there is no automatic job only for one that should have a lane", () => {
    expect(madeBy({ id: "x", type: "silver_table", status: "implemented" }, [])).toBe("자동 작업 없음");
    expect(madeBy({ id: "x", type: "silver_table", unscheduled: "needs_job" }, [])).toBe("자동 작업 없음");
    expect(madeBy({ id: "x", type: "serving_surface", surface_kind: "tiles" }, [])).toBe("자동 작업 없음");
    expect(madeBy({ id: "x", type: "gold_table", unscheduled: "replaced", status: "implemented" }, [])).toBe("새 표로 바뀜");
    expect(madeBy({ id: "x", type: "silver_table", status: "contract_only" }, [])).toBe("아직 안 만듦");
    expect(madeBy({ id: "x", type: "source_group", status: "disabled" }, [])).toBe("꺼 둠");
    expect(madeBy({ id: "x", type: "serving_group", status: "schema_defined" }, [])).toBe("해당 없음");
  });
});

describe("a lane", () => {
  it("reads what it does not make", () => {
    const work = laneWork(graph, all, load);
    expect([ids(work.reads), ids(work.makes)]).toEqual([["source"], ["silver-a", "silver-b"]]);
    const chain = laneWork(graph, all, lane("chain", ["e-source-a", "e-a-gold"]));
    expect([ids(chain.reads), ids(chain.makes)]).toEqual([["source"], ["silver-a", "gold"]]);
  });
});
