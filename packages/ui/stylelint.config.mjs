// 부품의 CSS 는 앱(Lynx)도 받을 수 있는 것만 쓴다. 속성 목록은 Lynx 가 내는 것을 그대로 읽는다.
// 색, 글자 크기, 모서리, 움직임은 토큰으로만 적는다. 브라우저에만 있는 것은 web/ 에 둔다.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const properties = JSON.parse(
  readFileSync(
    fileURLToPath(import.meta.resolve("@lynx-js/css-defines/property_index.json")),
    "utf8",
  ),
);

export default {
  rules: {
    "property-allowed-list": [...properties.flatMap(({ name }) => name ?? []), "/^--/"],
    "function-disallowed-list": ["linear", "color-mix", "light-dark", "rgb", "rgba", "hsl"],
    "selector-pseudo-class-allowed-list": ["not", "active"],
    "selector-pseudo-element-allowed-list": ["placeholder"],
    "selector-max-attribute": 0,
    "color-no-hex": true,
    "color-named": "never",
    "declaration-property-value-allowed-list": {
      "/color$/": ["/^var\\(--(fg|bg|line)-[\\w-]+\\)$/", "transparent", "inherit"],
      background: ["none"],
      "border-radius": ["/^var\\(--radius-[\\w-]+\\)$/", "inherit"],
      "font-size": ["/^var\\(--text-[\\w-]+-size\\)$/", "inherit"],
      "/^(transition|animation)$/": ["/^(?!.*\\d+m?s)/"],
    },
  },
};
