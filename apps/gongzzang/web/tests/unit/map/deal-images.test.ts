import { expect, it, vi } from "vitest";
import { type DealWriting, dealWriting } from "@/lib/map/deal-images";

// 글자마다 10px 인 글꼴.
vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
  measureText: (said: string) => ({ width: said.length * 10 }),
} as unknown as RenderingContext);

/** 그림 이름의 끝: 글자이거나, 빈틈이면 그 너비와 높이. */
const read = (writing: DealWriting | null) =>
  writing?.lines.map((line) => line.map((name) => name.split("|").slice(2).join("|")));

it("writes a price with an image for each digit, and one for each word between them", () => {
  const writing = dealWriting({ what: "호실", value: "12.8억", below: "26.09 · 3건", age: 0 });
  expect(read(writing)).toEqual([
    ["0|호실", "4|1", "0|1", "0|2", "0|.", "0|8", "0|억", "1|1"],
    ["0|2", "0|6", "0|.", "0|0", "0|9", "0| · ", "0|3", "0|건", "1|1"],
  ]);
  // 아랫줄이 더 길다: 열 글자와 양옆.
  expect(writing).toMatchObject({ width: 114, height: 36 });
});

it("keeps the prices and the counts of a region's kinds in line at the right", () => {
  const writing = dealWriting({
    name: "가상동",
    rows: [
      ["공장", "300만", "9건"],
      ["토지", "", "120건"],
    ],
  });
  const wide = (line: string[]) =>
    line.slice(0, -1).reduce((sum, name) => {
      const [first = "", second = ""] = name.split("|");
      return sum + (Number(second) === 17 ? Number(first) : second.length * 10);
    }, 0);
  // 종류, 가장 긴 값, 가장 긴 수, 사이.
  expect(read(writing)?.map(wide)).toEqual([114, 114, 114]);
  expect(writing).toMatchObject({ width: 130, height: 60 });
});
