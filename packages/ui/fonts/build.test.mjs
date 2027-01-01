// @vitest-environment node
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Blob, Face } from "harfbuzzjs";
import subsetFont from "subset-font";
import { afterAll, beforeAll, expect, it } from "vitest";

const made = mkdtempSync(join(tmpdir(), "fonts-"));
const out = join(made, "out");
// 흔히 쓰지 않아 뒤쪽 조각에 있을 글자.
const RARE = "뷁쫽";

/** 글꼴 파일이 그릴 수 있는 글자. */
async function drawnBy(file) {
  const font = await subsetFont(readFileSync(file), "", {
    keepAllGlyphs: true,
    targetFormat: "truetype",
  });
  return [...new Face(new Blob(font)).collectUnicodes()].sort((one, other) => one - other);
}

/** CSS 가 적은 조각: 파일의 이름과 글자. */
let slices;

beforeAll(() => {
  const words = join(made, "words");
  mkdirSync(words);
  writeFileSync(join(words, "a.json"), JSON.stringify({ said: RARE }));
  execFileSync(process.execPath, [join(import.meta.dirname, "build.mjs"), out, words]);
  slices = [
    ...readFileSync(join(out, "fonts.css"), "utf8").matchAll(
      /url\(\.\/(.+?)\).*?unicode-range:(.+?)\}/g,
    ),
  ].map(([, file, range]) => ({
    file,
    chars: range.split(",").flatMap((run) => {
      const [from, to = from] = run
        .slice(2)
        .split("-")
        .map((code) => Number.parseInt(code, 16));
      return Array.from({ length: to - from + 1 }, (_, nth) => from + nth);
    }),
  }));
}, 120_000);

afterAll(() => rmSync(made, { recursive: true }));

it("글꼴에 있는 글자는 모두 꼭 한 조각에 있어요", async () => {
  const said = slices.flatMap(({ chars }) => chars).sort((one, other) => one - other);
  expect(said).toEqual(await drawnBy(join(import.meta.dirname, "PerfectorySans.woff2")));
}, 60_000);

it("조각은 CSS 에 적힌 글자를 모두 그려요", async () => {
  const wrong = await Promise.all(
    slices.map(async ({ file, chars }) => {
      const drawn = new Set(await drawnBy(join(out, file)));
      return chars.every((char) => drawn.has(char)) ? [] : [file];
    }),
  );
  expect(wrong.flat()).toEqual([]);
}, 60_000);

it("화면의 글에 나오는 글자는 첫 조각에 있어요", () => {
  const first = new Set(slices[0].chars);
  expect([...RARE, ..."가A1"].filter((char) => !first.has(char.codePointAt(0)))).toEqual([]);
});
