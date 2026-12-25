import { describe, expect, it } from "vitest";
import { filled } from "./provider-values";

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
