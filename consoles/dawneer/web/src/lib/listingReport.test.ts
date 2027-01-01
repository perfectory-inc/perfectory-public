import { describe, expect, it } from "vitest";

import type { ListingState } from "../api/client";
import { decidedText, decisionEffects, decisionOutcome, decisionRequest, removedText } from "./listingReport";

const REPORT = "00000000-0000-7000-8000-000000000001";
const state = (changed: Partial<ListingState>) =>
  ({ publication: "unpublished", revision: "none", closed_reason: null, hidden: null, ...changed }) as ListingState;
const published = state({ publication: "published" });
const inReview = state({ revision: "in_review" });
const reported = state({ publication: "closed", closed_reason: "reported" });

describe("a report's decision", () => {
  it("sends days and what for only with a restriction, and no blank note", () => {
    expect(decisionRequest("seen", REPORT, "dismiss", " ", 30, ["other"], "사진이 다른 곳입니다")).toEqual({
      fingerprint: "seen",
      note: null,
      decision: { action: "decide_report", report_id: REPORT, decision: "dismiss", days: null },
    });
    expect(decisionRequest("seen", REPORT, "restrict", " 반복 ", 30, ["wrong_price"], "적다 만 글")).toMatchObject({
      note: "반복",
      decision: { decision: "restrict", days: 30, reasons: ["wrong_price"], told: null },
    });
    expect(decisionRequest("seen", REPORT, "restrict", "반복", 30, ["other"], " 사진이 다른 곳입니다 ")).toMatchObject({
      decision: { reasons: ["other"], told: "사진이 다른 곳입니다" },
    });
  });

  it("says a take-down closes, and tells its lister of, only a listing that is out", () => {
    const said = decisionEffects("take_down", 7, published).join(" ");
    expect(said).toContain("바로 내려가고");
    expect(said).toContain("올린 회원에게 매물이 내려갔다");
    for (const other of [inReview, reported, undefined])
      expect(decisionEffects("take_down", 7, other).join(" ")).not.toContain("매물을 올린 회원에게");
    expect(decisionEffects("take_down", 7, inReview)[0]).toContain("내릴 것이 없습니다");
    expect(decisionEffects("restrict", 30, published)[0]).toContain("30일");
  });

  it("says why staff took a listing down as its lister reads it, and that a decision was taken back", () => {
    const removed = { reason: null, report_reason: "other" } as const;
    expect(removedText(removed)).toBe("신고: 기타");
    expect(removedText({ reason: "같은 매물이 둘입니다", report_reason: null })).toBe("같은 매물이 둘입니다");
    expect(removedText({ ...removed, report_reason: null })).toBe("적힌 이유가 없습니다.");
    const decided = { decision: "take_down", note: "", restrict_until: null, reasons: null, told: null, decided_by: "1", decided_at: "", undone: null } as const;
    expect(decidedText(decided)).toBe("매물 내림");
    expect(decidedText({ ...decided, undone: { reason: "잘못 봄", undone_by: "1", undone_at: "" } })).toBe("매물 내림 (거둠)");
  });

  it("reports what the service did, not what was asked", () => {
    expect(decisionOutcome("take_down", published, reported)).toBe("매물을 내렸습니다.");
    expect(decisionOutcome("take_down", inReview, inReview)).toContain("내려간 매물은 없습니다");
    expect(decisionOutcome("take_down", reported, reported)).toContain("내려간 매물은 없습니다");
  });
});
