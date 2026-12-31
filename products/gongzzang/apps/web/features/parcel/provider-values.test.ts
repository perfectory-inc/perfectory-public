import { describe, expect, it } from "vitest";
import { filled, squareMetres } from "./provider-values";

describe("filled", () => {
  it("drops the register's empty and zero figures and keeps the rest as written", () => {
    expect([null, undefined, "", "0", "0.00", "12.5"].map(filled)).toEqual([
      false,
      false,
      false,
      false,
      false,
      true,
    ]);
  });
});

it("groups the digits of an area, and has none for a figure nobody filled", () => {
  expect(["16481.1", "0", null].map(squareMetres)).toEqual(["16,481.1", null, null]);
});
