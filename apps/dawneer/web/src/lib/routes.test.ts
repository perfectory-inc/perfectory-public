import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { flowFocus, flowHref, MENU, menuFor, RIGHTS, under } from "./routes";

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
    const member = read("foundation-platform/generated/openapi/member.v1.json").paths;
    const { reviewers } = read("foundation-platform/config/listing.contract.json")["x-listing"];
    const { policies } = read("foundation-platform/config/identity-route-policies.contract.json");
    const roles = Object.fromEntries(MENU.map((item) => [item.href, item.roles?.toSorted()]));
    for (const [href, path] of [
      ["/deals", "/v1/staff/deal-requests"],
      ["/talk-reports", "/v1/staff/conversation-reports"],
      ["/terms", "/v1/staff/terms"],
      ["/claims", "/v1/staff/claims"],
      ["/members", "/v1/staff/members/{member_id}/memberships"],
      ["/documents", "/v1/staff/documents"],
      ["/inquiries", "/v1/staff/inquiries"],
    ] as const)
      expect(roles[href], href).toEqual(member[path].get.security[0].staffToken.toSorted());
    for (const href of ["/listings", "/reports"]) expect(roles[href], href).toEqual(reviewers.toSorted());
    const asked = policies.map((each: { resource: string; action: string }) => `${each.resource}/${each.action}`);
    expect(asked).toEqual(expect.arrayContaining([...RIGHTS]));
  });

  it("gives each person their own menus", () => {
    const labels = (roles: string[], rights: string[] = []) => menuFor(roles, (right) => rights.includes(right)).map((item) => item.label);
    expect(labels([])).toEqual(["산업단지"]);
    expect(labels(["BrokerVerifier"])).toEqual(["산업단지", "회원·인증", "서류"]);
    expect(labels(["DealAgent"])).toEqual(["의뢰", "산업단지"]);
    expect(labels(["Admin"], ["foundation.metadata/read"])).toEqual(["의뢰", "데이터 흐름", "산업단지", "매물 검토", "매물 신고", "대화 신고", "약관", "회원·인증", "문의함", "권한 설정"]);
    const opens = (role: string) => menuFor([role], () => false).find(({ label }) => label === "회원·인증")?.href;
    expect([opens("BrokerVerifier"), opens("Operator")]).toEqual(["/claims", "/members"]);
  });
});
