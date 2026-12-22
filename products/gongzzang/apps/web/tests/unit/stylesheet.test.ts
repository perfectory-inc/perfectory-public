// @vitest-environment node

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { preprocessCSS, resolveConfig } from "vite";
import { expect, it } from "vitest";

it("the stylesheet holds the classes only the shared components use", async () => {
  const file = join(process.cwd(), "app/globals.css");
  const config = await resolveConfig({ configFile: false }, "build");
  const { code } = await preprocessCSS(readFileSync(file, "utf8"), file, config);
  // The dialog's own centring: without it the dialog opens off its place.
  expect(code).toContain(String.raw`.translate-x-\[-50\%\]`);
}, 30_000);
