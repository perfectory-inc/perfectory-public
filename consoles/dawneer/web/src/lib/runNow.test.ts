import { describe, expect, it } from "vitest";

import { runNowProblem, runsOf } from "./runNow";
import sido from "./sido-lanes.json";

describe("runNowProblem", () => {
  it("takes one line of 1 to 300 characters", () => {
    expect(runNowProblem("원천 회차 확인 뒤 한 번 돌림")).toBeUndefined();
    expect(runNowProblem("가".repeat(300))).toBeUndefined();
  });

  it("refuses a blank or a long reason", () => {
    expect(runNowProblem("   ")).toBeDefined();
    expect(runNowProblem("가".repeat(301))).toBeDefined();
  });
});

describe("runsOf", () => {
  it("counts a run a 시도 for a lane that builds each in its own and one for any other", () => {
    expect(runsOf("gold_parcel_real_transaction_versions_build")).toBe(sido.runs);
    expect(sido.runs).toBeGreaterThan(1);
    expect(runsOf("gold_parcel_ownership_versions_build")).toBe(1);
    expect(runsOf("onbid_public_auction_collect")).toBe(1);
  });
});
