// 웹 하나의 글꼴 조각과 CSS 를 만든다: node build.mjs <나올 폴더> <그 웹의 글(JSON)이 있는 폴더>…
// 화면의 글에 나오는 글자를 첫 조각 하나에 모은다. 나머지는 slices.txt 가 나눈 대로다: 한 줄이 조각 하나이고, 브라우저는
// 화면에 나온 글자의 조각만 받는다. 한 글자는 한 조각에만 있다.
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import subsetFont from "subset-font";
import ts from "typescript";

const HERE = fileURLToPath(new URL(".", import.meta.url));
const FAMILY = "Perfectory Sans";

/** 이 폴더의 부품이 화면에 적는 글. 주석은 화면에 안 나온다. */
function wordsInCode(folder) {
  const files = readdirSync(folder, { recursive: true, encoding: "utf8" });
  return files
    .filter((name) => /\.tsx?$/.test(name) && !/\.test\.|node_modules/.test(name))
    .map((name) => {
      const said = [];
      const walk = (node) => {
        if (ts.isStringLiteralLike(node) || ts.isJsxText(node) || ts.isTemplateLiteralToken(node))
          said.push(node.text);
        ts.forEachChild(node, walk);
      };
      const code = readFileSync(join(folder, name), "utf8");
      walk(ts.createSourceFile(name, code, ts.ScriptTarget.Latest, false, ts.ScriptKind.TSX));
      return said.join("");
    })
    .join("");
}

const ascii = String.fromCharCode(...Array.from({ length: 95 }, (_, nth) => 32 + nth));

const charsOf = (slice) =>
  slice.split(",").flatMap((part) => {
    const [from, to = from] = part.split("-").map((code) => Number.parseInt(code, 16));
    return Array.from({ length: to - from + 1 }, (_, nth) => from + nth);
  });

function rangeOf(chars) {
  const runs = [];
  for (const char of chars.toSorted((one, other) => one - other)) {
    const last = runs.at(-1);
    if (last?.[1] === char - 1) last[1] = char;
    else runs.push([char, char]);
  }
  return runs.map(
    ([from, to]) => `U+${from.toString(16)}${to > from ? `-${to.toString(16)}` : ""}`,
  );
}

const [out, ...folders] = process.argv.slice(2);
const words = folders.flatMap((folder) =>
  readdirSync(folder).map((name) => readFileSync(join(folder, name), "utf8")),
);
const first = new Set(
  [ascii, wordsInCode(join(HERE, "..")), ...words]
    .join("")
    .match(/./gsu)
    ?.map((one) => one.codePointAt(0)),
);
const font = readFileSync(join(HERE, "PerfectorySans.woff2"));
const slices = readFileSync(join(HERE, "slices.txt"), "utf8").trim().split("\n").map(charsOf);
const sheets = [
  slices.flat().filter((char) => first.has(char)),
  ...slices.map((chars) => chars.filter((char) => !first.has(char))),
].filter((chars) => chars.length > 0);

const made = createHash("sha256")
  .update(font)
  .update(readFileSync(fileURLToPath(import.meta.url)))
  .update(JSON.stringify(sheets))
  .digest("hex");
const css = join(out, "fonts.css");
const head = `/* ${made} */\n`;
if (!existsSync(css) || !readFileSync(css, "utf8").startsWith(head)) {
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  const whole = await subsetFont(font, undefined, {
    keepAllGlyphs: true,
    targetFormat: "truetype",
  });
  const faces = [];
  for (const [nth, chars] of sheets.entries()) {
    const file = nth === 0 ? "first.woff2" : `${nth}.woff2`;
    const some = await subsetFont(whole, String.fromCodePoint(...chars), { targetFormat: "woff2" });
    writeFileSync(join(out, file), some);
    faces.push(
      `@font-face{font-family:"${FAMILY}";font-display:swap;font-weight:400 800;src:url(./${file}) format("woff2");unicode-range:${rangeOf(chars)}}`,
    );
  }
  writeFileSync(css, `${head}${faces.join("\n")}\n`);
}
