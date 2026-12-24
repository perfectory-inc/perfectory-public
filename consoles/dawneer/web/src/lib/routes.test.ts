import { describe, expect, it } from "vitest";

import { FLOW_TABS, flowHref, MENU, movedTo, resolveRoute } from "./routes";

describe("routes", () => {
  it("sends the old 운영 현황 and 데이터 카탈로그 addresses to the 데이터 흐름 screen", () => {
    expect(movedTo("/operations")).toBe("/flow");
    expect(movedTo("/catalog")).toBe("/flow/catalog");
    expect(resolveRoute("/operations")).toEqual({ page: "flow", tab: "freshness", focus: null });
    expect(resolveRoute("/catalog")).toEqual({ page: "flow", tab: "catalog", focus: null });
    expect(movedTo("/flow")).toBeNull();
  });

  it("keeps collection freshness and the catalog search reachable from the flow screen", () => {
    // A lane's runs and checks are Dagster's own screen; the catalog search opens an entity's detail and lineage.
    expect(FLOW_TABS.map((tab) => tab.id)).toEqual(["freshness", "catalog"]);
    for (const tab of FLOW_TABS) expect(resolveRoute(`/flow/${tab.id}`)).toEqual({ page: "flow", tab: tab.id, focus: null });
    expect(resolveRoute("/flow/unknown")).toEqual({ page: "flow", tab: "freshness", focus: null });
  });

  it("opens the panel a link names", () => {
    expect(resolveRoute("/flow?node=silver-synthetic-table")).toEqual({
      page: "flow",
      tab: "freshness",
      focus: { kind: "dataset", id: "silver-synthetic-table" },
    });
    expect(resolveRoute("/flow/catalog?lane=gold_synthetic")).toEqual({
      page: "flow",
      tab: "catalog",
      focus: { kind: "lane", id: "gold_synthetic" },
    });
    expect(resolveRoute("/flow?node=a%20b")).toMatchObject({ focus: { kind: "dataset", id: "a b" } });
    expect(resolveRoute("/operations?node=x")).toMatchObject({ page: "flow", focus: { kind: "dataset", id: "x" } });
  });

  it("writes the addresses it reads", () => {
    for (const focus of [{ kind: "dataset", id: "a b&c" }, { kind: "lane", id: "load" }] as const) {
      expect(resolveRoute(flowHref("catalog", focus).slice(1))).toEqual({ page: "flow", tab: "catalog", focus });
    }
    expect(resolveRoute(flowHref("freshness").slice(1))).toEqual({ page: "flow", tab: "freshness", focus: null });
  });

  it("has one menu for the flow and none for the moved pages", () => {
    expect(MENU.map((item) => item.href)).toEqual(["#/", "#/flow", "#/complexes", "#/listings", "#/reports", "#/terms", "#/claims", "#/documents", "#/inquiries", "#/audit"]);
  });

  it("opens the terms versions", () => {
    expect(resolveRoute("/terms")).toEqual({ page: "terms" });
  });

  it("opens the claims, one claim and the member who made it", () => {
    const id = "00000000-0000-7000-8000-000000000001";
    expect(resolveRoute("/claims")).toEqual({ page: "claims", claimId: null });
    expect(resolveRoute(`/claims/${id}`)).toEqual({ page: "claims", claimId: id });
    expect(resolveRoute("/members")).toEqual({ page: "members", memberId: null });
    expect(resolveRoute(`/members/${id}`)).toEqual({ page: "members", memberId: id });
  });

  it("opens the documents and one document", () => {
    const id = "00000000-0000-7000-8000-000000000001";
    expect(resolveRoute("/documents")).toEqual({ page: "document-list", query: "" });
    expect(resolveRoute("/documents?show=all&kind=title_deed")).toEqual({ page: "document-list", query: "show=all&kind=title_deed" });
    expect(resolveRoute(`/documents/${id}`)).toEqual({ page: "document", documentId: id });
    expect(resolveRoute("/documents/not-an-id")).toEqual({ page: "review-list" });
  });

  it("opens the listing review queue and one listing", () => {
    expect(resolveRoute("/listings")).toEqual({ page: "listing-review-list" });
    expect(resolveRoute("/listings/00000000-0000-7000-8000-000000000001")).toEqual({
      page: "listing-review-item",
      listingId: "00000000-0000-7000-8000-000000000001",
    });
    expect(resolveRoute("/listings/not-an-id")).toEqual({ page: "review-list" });
  });

  it("opens the report queue and one report", () => {
    expect(resolveRoute("/reports")).toEqual({ page: "report-list" });
    expect(resolveRoute("/reports/00000000-0000-7000-8000-000000000001/00000000-0000-7000-8000-000000000002")).toEqual({
      page: "report-item",
      listingId: "00000000-0000-7000-8000-000000000001",
      reportId: "00000000-0000-7000-8000-000000000002",
    });
    expect(resolveRoute("/reports/not-an-id")).toEqual({ page: "review-list" });
  });

  it("opens the inquiry list and one mail", () => {
    expect(resolveRoute("/inquiries")).toEqual({ page: "inquiries", inquiryId: null });
    expect(resolveRoute("/inquiries/abc123")).toEqual({ page: "inquiries", inquiryId: "abc123" });
    expect(resolveRoute("/inquiries/a/b")).toEqual({ page: "review-list" });
  });

  it("still finds the other screens", () => {
    expect(resolveRoute("/")).toEqual({ page: "review-list" });
    expect(resolveRoute("/items/00000000-0000-0000-0000-000000000001")).toEqual({
      page: "review-item",
      itemId: "00000000-0000-0000-0000-000000000001",
    });
    expect(resolveRoute("/complexes")).toEqual({ page: "complexes", complexId: null });
    expect(resolveRoute("/complexes/00000000-0000-4000-8000-000000000001")).toEqual({
      page: "complexes",
      complexId: "00000000-0000-4000-8000-000000000001",
    });
  });

  it("opens the audit chain by account and by object", () => {
    expect(resolveRoute("/audit")).toEqual({ page: "audit", actor: null, objectType: null, objectId: null });
    expect(resolveRoute("/audit/actor/me")).toEqual({ page: "audit", actor: "me", objectType: null, objectId: null });
    expect(resolveRoute("/audit/actor/00000000-0000-4000-8000-0000000000aa")).toEqual({
      page: "audit",
      actor: "00000000-0000-4000-8000-0000000000aa",
      objectType: null,
      objectId: null,
    });
    expect(resolveRoute("/audit/object/job/shape_ledger_check")).toEqual({
      page: "audit",
      actor: null,
      objectType: "job",
      objectId: "shape_ledger_check",
    });
    expect(resolveRoute("/audit/object/file/tools%2Fhost.json%23%2Fx")).toMatchObject({ objectId: "tools/host.json#/x" });
    expect(resolveRoute("/audit/object/job/%E0%A4%A")).toEqual({ page: "review-list" });
    expect(resolveRoute("/audit/actor/someone")).toEqual({ page: "review-list" });
  });
});
