import { expect, it, vi } from "vitest";
import common from "./ko.json";
import deals from "./messages/deals.ko.json";
import me from "./messages/me.ko.json";
import { together, translationsFrom } from "./translations";

it("모르는 값에는 글의 이름 대신 알 수 없음이라 하고, 설명은 비운다", () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const read = translationsFrom(me, deals);
  /** 서버가 화면보다 먼저 배운 값. */
  const learned = "brand_new" as "open";
  expect(read("me.card")(`standing.${learned}`)).toBe(common.common.unknown);
  expect(read("deals")(`status.buy.${learned as string as "ended"}.what`)).toBe("");
  expect(read("me.card")("standing.open")).toBe(me.me.card.standing.open);
});

it("이름이 같은 묶음은 그 안을 합치고, 미리 풀어 둔 글은 그대로 둔다", () => {
  const seen = [["count", 1], "건"];
  const files = [{ find: { list: { title: "목록" } } }, { find: { list: { seen }, land: "땅" } }];
  expect(together(...files)).toEqual({ find: { list: { title: "목록", seen }, land: "땅" } });
  expect(files[0]).toEqual({ find: { list: { title: "목록" } } });
});
