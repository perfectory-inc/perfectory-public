// @vitest-environment node
import { describe, expect, it } from "vitest";
import { applyFiltersPatch, DEFAULT_LISTING_FILTERS, toCql2 } from "./filters";

describe("toCql2", () => {
  it("no filter is no CQL2", () => {
    expect(toCql2(DEFAULT_LISTING_FILTERS)).toBeUndefined();
  });

  it("one filter stands alone; more are joined by and, ranges on their set bounds only", () => {
    expect(JSON.parse(toCql2({ deal_type: ["sale"] }) ?? "")).toEqual({
      op: "in",
      args: [{ property: "deal_type" }, ["sale"]],
    });
    expect(
      JSON.parse(
        toCql2({
          category: ["factory"],
          sale_price_krw: [undefined, 500_000_000],
          price_negotiable: true,
        }) ?? "",
      ),
    ).toEqual({
      op: "and",
      args: [
        { op: "in", args: [{ property: "category" }, ["factory"]] },
        { op: "<=", args: [{ property: "sale_price_krw" }, 500_000_000] },
        { op: "=", args: [{ property: "price_negotiable" }, true] },
      ],
    });
  });
});

describe("applyFiltersPatch", () => {
  it("a code prefix is a CQL2 like", () => {
    const starts = (code: string) => ({
      op: "like",
      args: [{ property: "admin_code" }, `${code}%`],
    });
    expect(JSON.parse(toCql2({ admin_code: ["98", "99"] }) ?? "")).toEqual({
      op: "or",
      args: [starts("98"), starts("99")],
    });
    expect(JSON.parse(toCql2({ admin_code: "99999" }) ?? "")).toEqual({
      op: "like",
      args: [{ property: "admin_code" }, "99999%"],
    });
  });

  it("a cleared filter, an empty list and an unbounded range are dropped", () => {
    const set = applyFiltersPatch(DEFAULT_LISTING_FILTERS, {
      category: ["land"],
      deposit_krw: [1, undefined],
    });
    expect(applyFiltersPatch(set, { category: [], deposit_krw: [undefined, undefined] })).toEqual(
      {},
    );
    expect(applyFiltersPatch(set, { category: undefined })).toEqual({
      deposit_krw: [1, undefined],
    });
  });
});
