import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { Trend } from "@/parts/trend";

const lineOf = (years: number[]) =>
  render(<Trend label="값" last="1" years={years.map((year) => ({ year, value: year }))} />)
    .container.querySelector(".trend__line")
    ?.getAttribute("d");

it("joins years that follow each other, and leaves a gap where a year has no value", () => {
  expect(lineOf([2095, 2096, 2098, 2099])?.replace(/[^ML]/g, "")).toBe("MLML");
});

it("draws nothing for one year: a single value has no trend", () => {
  expect(lineOf([2099])).toBeUndefined();
});
