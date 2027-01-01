import { expect, it } from "vitest";
import { figure, squareMetres } from "./provider-values";

it("drops the register's empty and zero figures and keeps the rest as written", () => {
  expect([null, undefined, 0, 12].map(figure)).toEqual([null, null, null, "12"]);
});

it("groups the digits of an area, and has none for a figure nobody filled", () => {
  expect([16481.1, 0, null].map(squareMetres)).toEqual(["16,481.1", null, null]);
});
