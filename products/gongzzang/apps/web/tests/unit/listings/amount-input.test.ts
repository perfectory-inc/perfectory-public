import { describe, expect, it } from "vitest";
import { typedAmount } from "@/components/listings/amount-input";

/** `|` is the caret. */
function type(text: string): string {
  const { shown, caret } = typedAmount(text.replace("|", ""), text.indexOf("|"));
  return `${shown.slice(0, caret)}|${shown.slice(caret)}`;
}

describe("typedAmount", () => {
  it("writes the commas and keeps the caret by its digit", () => {
    expect(type("1234|")).toBe("1,234|");
    expect(type("12|,345")).toBe("12|,345");
    expect(type("1,9|234")).toBe("19|,234");
    expect(type("|")).toBe("|");
  });

  it("moves past a comma that Backspace took, so the next one takes a digit", () => {
    expect(type("1|234")).toBe("1|,234");
  });

  it("reads digits only, no more than a number holds", () => {
    expect(typedAmount("12억 원", 5)).toEqual({ amount: 12, shown: "12", caret: 2 });
    expect(typedAmount("0050", 4).amount).toBe(50);
    expect(typedAmount("9".repeat(20), 20).amount).toBe(999_999_999_999_999);
  });
});
