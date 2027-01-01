import { describe, expect, it } from "vitest";

import type { DataStatus } from "@perfectory/platform/data-catalog";
import { countStates, DATA_STATE_WORD, DATA_STATES, dataLines } from "./dataStatus";

const source = (name: string, state: DataStatus["sources"][string]["state"], more = {}) => ({ name, state, why: "", screens: [], ...more });

describe("the data status list", () => {
  it("puts sources of one name on one line in their worst state, the bad lines first, and its counts add up", () => {
    const lines = dataLines({
      judged_at: "2026-01-02T08:00:00Z",
      current: true,
      sources: {
        a__one: source("나무", "ok", { newest_at: "2026-01-02T08:00:00Z", as_of: "2025-12-31", screens: ["지도"], cadence: "매달" }),
        a__two: source("나무", "failed", { why: "자료를 받는 작업이 실패했습니다.", lane: "a_collect", newest_at: "2026-01-01T08:00:00Z", screens: ["검색"], cadence: "매달" }),
        b: source("돌", "paused"),
        c: source("가지", "not_collected"),
      },
      steps: [],
      datasets: {},
    });
    expect(lines.map((line) => [line.name, line.state])).toEqual([
      ["나무", "failed"],
      ["돌", "paused"],
      ["가지", "not_collected"],
    ]);
    expect(lines[0]).toMatchObject({ lane: "a_collect", newestAt: "2026-01-02T08:00:00Z", asOf: "2025-12-31", cadence: "매달", screens: ["검색", "지도"] });
    const counts = countStates(lines);
    expect(counts).toEqual({ failed: 1, late: 0, paused: 1, unjudged: 0, ok: 0, not_collected: 1 });
    expect(Object.values(counts).reduce((sum, count) => sum + count, 0)).toBe(lines.length);
    expect(DATA_STATES.map((state) => DATA_STATE_WORD[state])).toEqual(["실패", "늦음", "일부러 멈춤", "확인 전", "정상", "받지 않음"]);
  });
});
