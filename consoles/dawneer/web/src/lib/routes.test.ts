import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { flowFocus, flowHref, MENU, menuFor, under } from "./routes";

describe("routes", () => {
  it("reads back from an address what a link opens beside the flow screen", () => {
    const read = (href: string) => flowFocus(new URL(href, "https://console.example.test").searchParams);
    for (const focus of [{ kind: "dataset", id: "a b&c" }, { kind: "lane", id: "load" }] as const) expect(read(flowHref("catalog", focus))).toEqual(focus);
    expect(read(flowHref("status"))).toBeNull();
  });

  it("has a screen at each menu's address, and marks one menu alone at each address", () => {
    for (const { href, also = [] } of MENU)
      for (const path of [href, ...also]) expect(existsSync(`src/app/(console)${path}/page.tsx`), path).toBe(true);
    const at = (pathname: string) => MENU.filter((item) => under(item, pathname)).map(({ href }) => href);
    expect(at("/talks/1")).toEqual(["/deals"]);
    expect(at("/deals/1/send")).toEqual(["/deals"]);
    expect(at("/dealsx")).toEqual([]);
    expect(at("/claims/1")).toEqual(["/claims"]);
    // Of the two menus with this name a person has one.
    expect(at("/members")).toEqual(["/claims", "/members"]);
  });

  it("shows a menu to those whom the API lets read its first page, and to nobody else", () => {
    const read = (path: string) => JSON.parse(readFileSync(`../../../platforms/${path}`, "utf8"));
    const opens = (document: string, path: string) =>
      read(`foundation-platform/generated/openapi/${document}.v1.json`).paths[path].get.security[0].staffToken.toSorted();
    const { reviewers } = read("foundation-platform/config/listing.contract.json")["x-listing"];
    const roles = Object.fromEntries(MENU.map((item) => [item.href, item.roles.toSorted()]));
    for (const [href, document, path] of [
      ["/deals", "member", "/v1/staff/deal-requests"],
      ["/lineage", "lineage-review", "/catalog/v1/lineage-review/items"],
      ["/flow", "data-catalog", "/data-catalog/v1/data-status"],
      // It reads what everyone may: every one of staff opens it, as this route.
      ["/complexes", "catalog", "/catalog/v1/pipeline-graph"],
      ["/talk-reports", "member", "/v1/staff/conversation-reports"],
      ["/terms", "member", "/v1/staff/terms"],
      ["/claims", "member", "/v1/staff/claims"],
      ["/members", "member", "/v1/staff/members/{member_id}/memberships"],
      ["/documents", "member", "/v1/staff/documents"],
      ["/inquiries", "member", "/v1/staff/inquiries"],
      ["/audit", "data-catalog", "/data-catalog/v1/audit/events"],
    ] as const)
      expect(roles[href], href).toEqual(opens(document, path));
    for (const href of ["/listings", "/reports"]) expect(roles[href], href).toEqual(reviewers.toSorted());
  });

  it("gives each person their own menus", () => {
    const labels = (...roles: string[]) => menuFor(roles).map((item) => item.label);
    expect(labels()).toEqual([]);
    expect(labels("BrokerVerifier")).toEqual(["산업단지", "회원·인증", "서류"]);
    expect(labels("DealAgent")).toEqual(["의뢰", "산업단지"]);
    expect(labels("LineageSteward")).toEqual(["필지 계보 검토", "데이터 흐름", "산업단지"]);
    expect(labels("AuditReader")).toEqual(["산업단지", "감사 기록"]);
    expect(labels("Admin")).toEqual([
      "의뢰",
      "필지 계보 검토",
      "데이터 흐름",
      "산업단지",
      "매물 검토",
      "매물 신고",
      "대화 신고",
      "약관",
      "회원·인증",
      "문의함",
      "감사 기록",
      "권한 설정",
    ]);
    const opens = (role: string) => menuFor([role]).find(({ label }) => label === "회원·인증")?.href;
    expect([opens("BrokerVerifier"), opens("Operator")]).toEqual(["/claims", "/members"]);
  });
});
