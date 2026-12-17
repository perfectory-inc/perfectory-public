import { describe, expect, it } from "vitest";

import { focusTarget } from "./FlowPage";

describe("a link into the map", () => {
  const known = new Set(["shown-table", "hidden-table"]);
  const shown = new Set(["shown-table"]);

  it("opens a shown dataset as it is", () => {
    expect(focusTarget({ kind: "dataset", id: "shown-table" }, shown, known)).toEqual({
      selection: { kind: "dataset", id: "shown-table" },
      everything: false,
    });
  });

  it("shows every connection for a dataset the plain view hides", () => {
    expect(focusTarget({ kind: "dataset", id: "hidden-table" }, shown, known)?.everything).toBe(true);
  });

  it("opens a lane's panel, and nothing for a dataset the map does not have", () => {
    expect(focusTarget({ kind: "lane", id: "gold_synthetic" }, shown, known)?.selection).toEqual({ kind: "lane", id: "gold_synthetic" });
    expect(focusTarget({ kind: "dataset", id: "gone" }, shown, known)).toBeNull();
  });
});
