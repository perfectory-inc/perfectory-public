import { describe, expect, it } from "vitest";

import type { PipelineGraph } from "../api/client";
import { freshnessRows } from "./operations";

describe("collection freshness", () => {
  it("lists every bound node, keeps one the live check did not see, and shows the worst first", () => {
    const graph: PipelineGraph = {
      nodes: [
        { id: "declared-only", title: "not bound" },
        { id: "loaded", title: "Synthetic silver", runtime_bindings: [{ kind: "lakehouse_contract", value: "silver.synthetic" }] },
        { id: "collected", title: "Synthetic source", runtime_bindings: [{ kind: "ingestion_source", value: "synthetic" }] },
        { id: "silent", table_name: "silver.silent", runtime_bindings: [{ kind: "lakehouse_contract", value: "silver.silent" }] },
      ],
      runtime: {
        database_ready: true,
        nodes: {
          loaded: { status: "healthy", reason: "rows", observed: { recorded_at_unix_seconds: 1767337200 } },
          collected: { status: "failed", reason: "failed run", observed: { finished_at_unix_seconds: 1767340800 } },
        },
      },
    };
    const rows = freshnessRows(graph);
    expect(rows.map((row) => [row.nodeId, row.status])).toEqual([
      ["collected", "failed"],
      ["silent", "unknown"],
      ["loaded", "healthy"],
    ]);
    expect(rows[0]?.observedAt).toBe("2026-01-02T08:00:00.000Z");
    expect(rows[1]?.title).toBe("silver.silent");
    expect(rows[1]?.observedAt).toBeNull();
  });
});
