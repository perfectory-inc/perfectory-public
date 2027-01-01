import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, it } from "vitest";
import measured from "./measured-accuracy.json";

it("says how often a deal is placed right only while the weights it was measured with place them", () => {
  const contract = resolve(
    __dirname,
    "../../../../../../../../platforms/foundation-platform/datasets/sources/rt-molit/rt-molit-real-transaction.contract.json",
  );
  const { place_inference } = JSON.parse(readFileSync(contract, "utf8"));
  const weights = Object.entries(place_inference).filter(([, value]) => typeof value !== "string");
  const digest = createHash("sha256").update(JSON.stringify(weights)).digest("hex");
  expect(measured.placed_by).toBe(Object.keys(measured.regions).length > 0 ? digest : null);
});
