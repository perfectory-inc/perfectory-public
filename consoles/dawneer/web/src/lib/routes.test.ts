import { existsSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { opened } from "./opened";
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

  it("gives each person their own menus", () => {
    const labels = (...roles: string[]) => menuFor(opened(roles)).map((item) => item.label);
    expect(labels()).toEqual(["산업단지"]);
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
    const opens = (role: string) => menuFor(opened([role])).find(({ label }) => label === "회원·인증")?.href;
    expect([opens("BrokerVerifier"), opens("Operator")]).toEqual(["/claims", "/members"]);
  });
});
