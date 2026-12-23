import { describe, expect, it } from "vitest";

import { runNowProblem, runsOf } from "./runNow";

describe("runNowProblem", () => {
  it("takes one line of 1 to 300 characters", () => {
    expect(runNowProblem("원천 회차 확인 뒤 한 번 돌림")).toBeNull();
    expect(runNowProblem("가".repeat(300))).toBeNull();
  });

  it("refuses a blank, a long or a multi-line reason", () => {
    expect(runNowProblem("   ")).not.toBeNull();
    expect(runNowProblem("가".repeat(301))).not.toBeNull();
    expect(runNowProblem("two\nlines")).not.toBeNull();
  });
});

describe("runsOf", () => {
  it("counts a run a 시도 for a lane cut into 시도 and one for any other", () => {
    expect(runsOf("gold_parcel_price_versions_build")).toBe(17);
    expect(runsOf("onbid_public_auction_collect")).toBe(1);
  });
});
