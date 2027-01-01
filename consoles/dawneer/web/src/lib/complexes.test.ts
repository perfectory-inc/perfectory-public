import { describe, expect, it } from "vitest";

import type { Complex } from "../api/client";
import { complexesFound, sidosOf, statusesOf } from "./complexes";

const one = (official_complex_code: string, name: string, more: Partial<Complex> = {}): Complex => ({
  complex_id: official_complex_code,
  official_complex_code,
  name,
  kind_raw: "일반",
  status_raw: "조성완료",
  profile_object_key: `serving/industrial_complex/profile/${official_complex_code}.json`,
  content_sha256: "0",
  ...more,
});
const ALL = [
  one("999030", "합성다", { sido_code: "98", sido_name: "합성도", official_area_sqm: "900.5", status_raw: "준비중" }),
  one("999010", "합성나", { sido_code: "99", sido_name: "합성시", official_area_sqm: "10000" }),
  one("99902A", "합성가 A구역", { sido_code: "99", sido_name: null }),
];
const names = (filter: Parameters<typeof complexesFound>[1]) => complexesFound(ALL, filter).map(({ name }) => name);

describe("the complexes a filter finds", () => {
  it("finds part of a name or of a number, whatever its case, and all without one", () => {
    expect(names({ q: " a구역 " })).toEqual(["합성가 A구역"]);
    expect(names({ q: "99902a" })).toEqual(["합성가 A구역"]);
    expect(names({ q: "" })).toHaveLength(3);
    expect(names({ q: "없는 곳" })).toEqual([]);
  });

  it("holds to every condition at once", () => {
    expect(names({ sidoCode: "99" })).toEqual(["합성가 A구역", "합성나"]);
    expect(names({ sidoCode: "98", status: "준비중" })).toEqual(["합성다"]);
    expect(names({ sidoCode: "99", status: "준비중" })).toEqual([]);
  });

  it("orders by name, by area as a number with the unknown last, or by code", () => {
    expect(names({})).toEqual(["합성가 A구역", "합성나", "합성다"]);
    expect(names({ sort: "area" })).toEqual(["합성나", "합성다", "합성가 A구역"]);
    expect(names({ sort: "code" })).toEqual(["합성나", "합성가 A구역", "합성다"]);
  });

  it("offers each 시도 once, by the name any of its complexes gives", () => {
    expect(sidosOf(ALL)).toEqual([
      { value: "98", label: "합성도" },
      { value: "99", label: "합성시" },
    ]);
  });

  it("offers each word of the source once, and none for a complex without one", () => {
    expect(statusesOf([...ALL, one("999040", "합성라", { status_raw: null })])).toEqual([
      { value: "조성완료", label: "조성완료" },
      { value: "준비중", label: "준비중" },
    ]);
  });
});
