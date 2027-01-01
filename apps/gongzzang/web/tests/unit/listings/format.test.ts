// @vitest-environment node
import { expect, it } from "vitest";
import { formatAreaRound, formatAreaWide, formatPricePerPyeong } from "@/lib/listings/format";

it("says an area whole, a complex's in the large unit, and a price by 3.3㎡", () => {
  expect(formatAreaRound(1652.4, false)).toBe("1,652㎡");
  expect(formatAreaRound(1652.4, true)).toBe("500평");
  expect(formatAreaWide(1_234_567, false)).toBe("1.23㎢");
  expect(formatAreaWide(1_234_567, true)).toBe("37만평");
  expect(formatPricePerPyeong(1_000_000)).toBe("331만");
  expect(formatPricePerPyeong(17_000)).toBe("5.6만");
});
