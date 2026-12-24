// 토큰(JSON)에서 CSS 변수와, 화면이 고를 수 있는 이름의 타입을 만든다.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { spring } from "motion";
import StyleDictionary from "style-dictionary";

const ROOT = new URL("..", import.meta.url);
const read = (path) => readFileSync(new URL(path, ROOT), "utf8");
const HEAD = "/* 생성된 파일. 고칠 곳은 tokens/*.json 이고, `pnpm generate` 가 다시 쓴다. */";

const VALUES = {
  spring: ([stiffness, damping]) => String(spring({ stiffness, damping, keyframes: [0, 1] })),
};
/** 움직임을 줄여 달라고 한 사람에게는 누름도 도는 것도 멈춘다. */
const STILL = { spring: "0ms", duration: "0ms", scale: 1 };

StyleDictionary.registerTransform({
  name: "web/value",
  type: "value",
  filter: ({ $type }) => $type in VALUES,
  transform: ({ $type, $value }) => VALUES[$type]($value),
});
StyleDictionary.registerFormat({
  name: "web/css",
  format: ({ dictionary }) => {
    const line = (token) => {
      if (token.$type !== "text") {
        const [, group, step] = /^\{(\w+)\.?([\w-]*)\}$/.exec(token.original.$value) ?? [];
        return [
          `--${token.path.join("-")}: ${group ? `var(--${[group, step].filter(Boolean).join("-")})` : token.$value};`,
        ];
      }
      const [size, height, weight] = token.$value;
      const name = `--${token.path.join("-")}`;
      return [
        `${name}-size: ${size}px;`,
        `${name}-line: ${height}px;`,
        `${name}-weight: ${weight};`,
      ];
    };
    const still = dictionary.allTokens
      .filter(({ $type }) => $type in STILL)
      .map(({ $type, path }) => `--${path.join("-")}: ${STILL[$type]};`);
    return `${HEAD}
:root {
  ${dictionary.allTokens.flatMap(line).join("\n  ")}
}

@media (prefers-reduced-motion: reduce) {
  :root {
    ${still.join("\n    ")}
  }
}
`;
  },
});

/** 만들어질 파일: 저장소 자리 → 내용 */
export async function generate() {
  const [css] = await new StyleDictionary({
    tokens: { ...JSON.parse(read("tokens/base.json")), ...JSON.parse(read("tokens/roles.json")) },
    log: { verbosity: "silent" },
    platforms: {
      css: { transforms: ["web/value"], files: [{ destination: "tokens.css", format: "web/css" }] },
    },
  }).formatPlatform("css");
  const groups = Object.entries(JSON.parse(read("tokens/roles.json"))).map(([group, tokens]) => [
    group,
    Object.keys(tokens).filter((name) => name !== "$type"),
  ]);
  const classes = readdirSync(new URL("parts", ROOT))
    .filter((name) => name.endsWith(".css"))
    .map((name) => read(`parts/${name}`).replace(/\/\*[\s\S]*?\*\//g, ""));
  groups.push([
    "class",
    [...new Set(classes.join("").match(/(?<=\.)[a-z][\w-]*(?=[^{}]*\{)/g))].sort(),
  ]);
  const type = ([group, names]) =>
    `export type ${group[0].toUpperCase()}${group.slice(1)}Name =\n${names.map((name) => `  | "${name}"`).join("\n")};\n`;
  return {
    "generated/tokens.css": css.output,
    "generated/names.ts": `${HEAD}\n\n${groups.map(type).join("\n")}`,
  };
}

if (
  process.argv[1] &&
  import.meta.url.endsWith(process.argv[1].replaceAll("\\", "/").split("/").pop())
) {
  for (const [path, text] of Object.entries(await generate()))
    writeFileSync(new URL(path, ROOT), text);
}
