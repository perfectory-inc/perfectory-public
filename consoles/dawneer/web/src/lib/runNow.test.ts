import { describe, expect, it } from "vitest";

import { runNowProblem } from "./runNow";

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
