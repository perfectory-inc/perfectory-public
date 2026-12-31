import { expect, it } from "vitest";
import { requestIdOf } from "./request-id";

const numberOf = (headers: Record<string, string>) =>
  requestIdOf(new Headers(headers), ["cf-ray", "x-amz-cf-id"]);

it("takes the number of the nearest edge that gave one", () => {
  const far = { "x-amz-cf-id": "Ab_c-1==", "x-request-id": "mine" };
  expect(numberOf(far)).toBe("Ab_c-1==");
  expect(numberOf({ ...far, "cf-ray": "9f1c0d-ICN" })).toBe("9f1c0d-ICN");
});

it.each([
  ["no edge gave one", { "x-request-id": "mine" }],
  ["it is empty", { "cf-ray": "" }],
  ["it holds what a service would not take", { "cf-ray": "a b" }],
  ["it is too long", { "cf-ray": "a".repeat(65) }],
])("makes a new one each time when %s", (_, headers: Record<string, string>) => {
  const numbers = [numberOf(headers), numberOf(headers)];
  for (const number of numbers) expect(number).toMatch(/^[\da-f-]{36}$/);
  expect(new Set(numbers).size).toBe(2);
});
