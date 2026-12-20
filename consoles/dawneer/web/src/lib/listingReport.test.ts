import { describe, expect, it } from "vitest";

import { decisionReady, decisionRequest } from "./listingReport";

describe("a report's decision", () => {
  it("needs a note for every decision but dismiss", () => {
    expect(decisionReady("dismiss", "")).toBe(true);
    expect(decisionReady("take_down", "  ")).toBe(false);
    expect(decisionReady("warn", "사진이 다른 매물")).toBe(true);
  });

  it("sends days only with a restriction and no blank note", () => {
    expect(decisionRequest("dismiss", " ", 30)).toEqual({ decision: "dismiss", note: null, days: null });
    expect(decisionRequest("restrict", " 반복 ", 30)).toEqual({ decision: "restrict", note: "반복", days: 30 });
  });
});
