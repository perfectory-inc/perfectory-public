// @vitest-environment node
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { generate } from "../../codegen/gen-schemas.mjs";

// 2026-10-29: an old build of this web refused a document of the next major: its own list of version strings no longer
// matched what the foundation published. The web parses what the foundation's schema registry says.
const REPOSITORY = resolve(__dirname, "../../../../../..");
describe("the web parses what the schema registry says", () => {
  it("commits exactly what pnpm gen:schemas generates from the registry", () => {
    const files = generate(REPOSITORY);
    expect(files.length).toBeGreaterThan(0);
    for (const file of files) {
      expect(readFileSync(resolve(REPOSITORY, file.path), "utf8"), file.path).toBe(file.text);
    }
  });
});
