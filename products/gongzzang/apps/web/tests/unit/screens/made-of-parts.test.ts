// @vitest-environment node

import { globSync, readFileSync } from "node:fs";
import { expect, it } from "vitest";

/** 이 줄이 있는 파일에서는 `className`·`style`과 날 `<button>`이 타입 오류예요. */
const PRAGMA = "/** @jsxImportSource @perfectory/ui */\n";

it("화면은 모두 공통 부품으로만 그려요", () => {
  const drawn = ["screens", "features"].flatMap((folder) =>
    globSync(`${folder}/**/*.tsx`, { exclude: ["**/*.test.tsx", "**/fact-words.tsx"] }),
  );
  expect(drawn.length).toBeGreaterThan(20);
  expect(drawn.filter((path) => !readFileSync(path, "utf8").startsWith(PRAGMA))).toEqual([]);
  expect(globSync("{screens,features}/**/*.{css,jsx,js}")).toEqual([]);
});
