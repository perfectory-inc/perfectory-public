import { expect, it } from "vitest";
import { addressOf, jibunOf, parcelAddress } from "./address";

// Repository-reserved synthetic PNUs (99999 range, public-repository-safety).
it.each([
  ["9999900000100120000", "12"],
  ["9999900000100120003", "12-3"],
  ["9999900000204450003", "산 445-3"],
])("%s reads as %s", (pnu, lot) => {
  expect(jibunOf(pnu, "산")).toBe(lot);
  expect(parcelAddress(pnu, "가상동", "산")).toBe(`가상동 ${lot}`);
  expect(parcelAddress(pnu, undefined, "산")).toBe(lot);
});

it("is its region and lot, or its lot alone where the region is not known", () => {
  expect(addressOf({ address: { region: "가상시 가상동", lot: "12-3" } })).toBe(
    "가상시 가상동 12-3",
  );
  expect(addressOf({ address: { region: null, lot: "산 12" } })).toBe("산 12");
});
