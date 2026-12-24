import { describe, expect, it } from "vitest";

import { COMPLEX_KIND_LABEL, DEVELOPMENT_STAGE_LABEL, label, sourceWord } from "./catalogLabels";

describe("catalog labels", () => {
  it("says a known code in Korean and shows an unknown one as it is", () => {
    expect(label(COMPLEX_KIND_LABEL, "urban_high_tech")).toBe("도시첨단");
    expect(label(COMPLEX_KIND_LABEL, "a_new_kind")).toBe("a_new_kind");
    expect(label(COMPLEX_KIND_LABEL, null)).toBe("—");
  });

  it("prefers the source's own word and falls back to the table only when it is absent", () => {
    expect(sourceWord("보상중", DEVELOPMENT_STAGE_LABEL, "compensating")).toBe("보상중");
    expect(sourceWord(null, DEVELOPMENT_STAGE_LABEL, "compensating")).toBe("보상중");
    expect(sourceWord("  ", DEVELOPMENT_STAGE_LABEL, "preparing")).toBe("준비중");
  });
});
