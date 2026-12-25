// @vitest-environment node

import { globSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { preprocessCSS, resolveConfig } from "vite";
import { beforeAll, describe, expect, it } from "vitest";

const NAMED_VALUE =
  /(?<![\w./-])(?:[a-z-]+:)*((?:bg|text|border(?:-[trblxy])?|ring(?:-offset)?|fill|stroke|rounded|shadow|font|leading|tracking)-[a-z][a-z0-9-]*)(?:\/\d+)?(?=[\s"'`])/g;

let css = "";
beforeAll(async () => {
  const file = join(process.cwd(), "app/globals.css");
  const config = await resolveConfig({ configFile: false }, "build");
  css = (await preprocessCSS(readFileSync(file, "utf8"), file, config)).code;
}, 30_000);

describe("the stylesheet", () => {
  it("holds the classes only the shared components use", () => {
    // The dialog's own centring: without it the dialog opens off its place.
    expect(css).toContain(String.raw`.translate-x-\[-50\%\]`);
  });

  it("makes every named colour, size, corner and shadow a screen asks for", () => {
    const unknown = globSync(
      ["{app,components,features,lib}/**/*.tsx", "../../packages/ui/**/*.tsx"],
      {
        exclude: ["**/node_modules/**", "**/*.test.tsx"],
      },
    ).flatMap((path) =>
      [...readFileSync(path, "utf8").matchAll(NAMED_VALUE)]
        .filter(([, name]) => !new RegExp(String.raw`${name}(?![\w-])`).test(css))
        .map(([, name]) => `${path}: ${name}`),
    );
    expect(unknown).toEqual([]);
  });

  /** What the script sets on the element: React Aria's measures, the room a phone's sheet leaves, and what the panels cover of the map. */
  const MEASURED = [
    "--trigger-width",
    "--disclosure-panel-height",
    "--sheet-scroll-padding-y",
    "--room",
    "--covered",
  ];

  it("reads no variable nothing sets", () => {
    const read = [...css.matchAll(/var\((--[\w-]+)\)/g)].map(([, name]) => name);
    const unset = read.filter(
      (name) =>
        !name?.startsWith("--radix-") &&
        !css.includes(`${name}:`) &&
        !MEASURED.includes(name ?? ""),
    );
    expect([...new Set(unset)]).toEqual([]);
  });
});
