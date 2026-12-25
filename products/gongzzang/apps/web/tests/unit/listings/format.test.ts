// @vitest-environment node
import { describe, expect, it } from "vitest";
import {
  formatAreaPyeong,
  formatAreaRound,
  formatAreaWide,
  formatPricePerPyeong,
  m2ToPyeong,
} from "@/lib/listings/format";

describe("m2ToPyeong + formatAreaPyeong", () => {
  it("1평 = 3.305 m²", () => {
    expect(m2ToPyeong(3.305)).toBeCloseTo(1.0, 1);
  });
  it("formatAreaPyeong 소수점 1자리", () => {
    expect(formatAreaPyeong(330.5)).toBe("100.0평");
    expect(formatAreaPyeong(33.05)).toBe("10.0평");
  });
});

it("says an area whole, a complex's in the large unit, and a price by 3.3㎡", () => {
  expect(formatAreaRound(1652.4, false)).toBe("1,652㎡");
  expect(formatAreaRound(1652.4, true)).toBe("500평");
  expect(formatAreaWide(1_234_567, false)).toBe("1.23㎢");
  expect(formatAreaWide(1_234_567, true)).toBe("37만평");
  expect(formatPricePerPyeong(1_000_000)).toBe("331만원");
});
