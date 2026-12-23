import { describe, expect, it } from "vitest";

import { decisionEffects, decisionOutcome, decisionReady, decisionRequest } from "./listingReport";

describe("a report's decision", () => {
  it("needs a note for every decision but dismiss", () => {
    expect(decisionReady("dismiss", "")).toBe(true);
    expect(decisionReady("take_down", "  ")).toBe(false);
    expect(decisionReady("warn", "사진이 다른 매물")).toBe(true);
  });

  it("sends days only with a restriction and no blank note", () => {
    expect(decisionRequest("dismiss", " ", 30)).toEqual({
      decision: "dismiss",
      note: null,
      days: null,
    });
    expect(decisionRequest("restrict", " 반복 ", 30)).toEqual({
      decision: "restrict",
      note: "반복",
      days: 30,
    });
  });

  it("says a take-down closes a listing at any status but closed", () => {
    expect(decisionEffects("take_down", 7, "published")[0]).toContain("바로 내려가고");
    expect(decisionEffects("take_down", 7, "in_review")[0]).toContain("바로 내려가고");
    expect(decisionEffects("take_down", 7, "closed")[0]).toContain("이미 내려가");
    expect(decisionEffects("restrict", 30, "published")[0]).toContain("30일");
  });

  it("reports what the service did, not what was asked", () => {
    expect(decisionOutcome("take_down", "published", "closed")).toBe("매물을 내렸습니다.");
    expect(decisionOutcome("take_down", "in_review", "closed")).toBe("매물을 내렸습니다.");
    expect(decisionOutcome("take_down", "closed", "closed")).toContain("이미 내려가");
  });
});
