// @vitest-environment node
import { readFileSync } from "node:fs";
import { expect, test } from "vitest";
import base from "./base.json";
import { generate } from "./build.mjs";
import roles from "./roles.json";

const tokens: Record<string, Record<string, { $value: unknown }>> = {
  ...(base as object),
  ...(roles as object),
};

test("만들어진 파일은 토큰에서 방금 만든 것과 같다", async () => {
  for (const [path, text] of Object.entries(await generate())) {
    expect(
      readFileSync(new URL(`../${path}`, import.meta.url), "utf8"),
      `${path}: pnpm generate`,
    ).toBe(text);
  }
});

const hex = (group: string, name: string): string => {
  const value = String(tokens[group]?.[name]?.$value);
  const [, to = "", step] = /^\{(\w+)\.?(\w*)\}$/.exec(value) ?? [];
  return step
    ? hex(to, step)
    : to
      ? String((tokens[to] as unknown as { $value: string }).$value)
      : value;
};
const luminance = (color: string) => {
  const [r = 0, g = 0, b = 0] = [1, 3, 5].map((at) => {
    const part = Number.parseInt(color.slice(at, at + 2), 16) / 255;
    return part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: string, b: string) => {
  const [light = 0, dark = 0] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (light + 0.05) / (dark + 0.05);
};

const SURFACES = ["surface", "hover", "sunken"];
const PAIRS: [fg: string, on: string[]][] = [
  ["primary", SURFACES],
  ["secondary", [...SURFACES, "neutral", "neutral-strong"]],
  ["tertiary", [...SURFACES, "neutral"]],
  ["brand", ["surface", "hover", "brand-weak", "brand-weak-strong"]],
  ["danger", ["surface", "hover", "danger-weak", "danger-weak-strong"]],
  ["positive", ["surface", "positive-weak"]],
  ["warning", ["surface", "warning-weak"]],
  ["inverse", ["brand", "brand-strong", "danger", "danger-strong", "solid", "solid-strong"]],
];
test.each(PAIRS.flatMap(([fg, on]) => on.map((bg) => [fg, bg] as const)))(
  "글자 %s 는 바탕 %s 위에서 읽힌다",
  (fg, bg) => {
    expect(contrast(hex("fg", fg), hex("bg", bg))).toBeGreaterThan(4.5);
  },
);
