import { describe, expect, it } from "vitest";
import {
  descriptionText,
  formatAgo,
  formatArea,
  formatAreaM2,
  formatAreaPyeong,
  formatBusinessNo,
  formatClock,
  formatDay,
  formatDistance,
  formatManwon,
  formatPnu,
  formatPrice,
  formatPriceKrw,
  formatPriceShort,
  formatSourceDay,
  formatTime,
  koreaClock,
  koreaToday,
  lotOfPnu,
} from "./index";

describe("금액과 면적", () => {
  it.each([
    [0, "0원"],
    [800_000, "800,000원"],
    [1_000_000, "100만원"],
    [345_678_000, "3억 4,567만 8,000원"],
    [1_500_000_000_000, "1조 5,000억원"],
  ])("%d원", (won, said) => expect(formatPriceKrw(won)).toBe(said));

  it.each([
    [0, "0원", "0원"],
    [450_000, "45만", "45만"],
    [612_300, "612,300원", "612,300원"],
    [18_500_000, "1,850만", "1,850만"],
    [3_850_000_000, "38억 5,000만", "38.5억"],
    [2_684_000_000, "26억 8,400만", "26.8억"],
    [345_678_000, "3억 4,567만 8,000원", "3.5억"],
  ])("%d원을 목록과 좁은 자리에", (won, listed, short) =>
    expect([formatPrice(won), formatPriceShort(won)]).toEqual([listed, short]),
  );

  it.each([
    [0, "0원"],
    [50, "50만원"],
    [8000, "8,000만원"],
    [20_000, "2억원"],
    [52_300, "5억 2,300만원"],
  ])("%d만원", (manwon, said) => expect(formatManwon(manwon)).toBe(said));

  it("㎡ 와 평", () => {
    expect(formatAreaM2(84.97)).toBe("84.97㎡");
    expect(formatAreaPyeong(400)).toBe("121평");
    expect(formatAreaPyeong(84.97)).toBe("25.7평");
    expect(formatAreaPyeong(330.45)).toBe("100평");
    expect(formatArea(3305.5)).toBe("3,305.5㎡ (1,000평)");
  });

  it("거리", () => {
    expect([850, 1000, 1249].map(formatDistance)).toEqual(["850m", "1km", "1.2km"]);
  });
});

describe("날짜는 보는 컴퓨터가 아니라 서울의 것", () => {
  // 서울에서는 다음 날 0시 5분.
  const at = "2026-11-30T15:05:00Z";

  it("날과 때", () => {
    expect(formatDay(at)).toBe("2026년 12월 1일");
    expect(formatDay("2015-03-02")).toBe("2015년 3월 2일");
    expect(formatTime(at)).toBe("2026. 12. 1. 오전 12:05");
    expect(formatClock(at)).toBe("오전 12:05");
    expect(koreaToday(new Date(at))).toBe("2026-12-01");
    expect(koreaClock(at)).toBe("00:05");
  });

  it.each([
    ["20990113", "2099.01.13"],
    ["2099-01-13", "2099.01.13"],
    ["2099-01", "2099.01"],
    ["209901", "2099.01"],
    ["209901131400", "2099.01.13 14:00"],
    ["20990113140030", "2099.01.13 14:00"],
    ["2099", "2099"],
    ["2099년 봄", "2099년 봄"],
  ])("공공 자료의 날 %s", (said, day) => expect(formatSourceDay(said)).toBe(day));

  it.each([
    [-5, "방금"],
    [59, "방금"],
    [60, "1분 전"],
    [3600, "1시간 전"],
    [47 * 3600, "47시간 전"],
    [48 * 3600, "2일 전"],
  ])("%d초 뒤", (seconds, said) =>
    expect(formatAgo(at, new Date(Date.parse(at) + seconds * 1000))).toBe(said),
  );
});

describe("번호", () => {
  it("모양이 맞을 때만 나눈다", () => {
    expect(formatBusinessNo("9999900001")).toBe("999-99-00001");
    expect(formatBusinessNo("99999")).toBe("99999");
    expect(lotOfPnu("9999900000203000001")).toBe("산 300-1");
    expect(formatPnu("9999900000100120000")).toBe("9999900000 12");
    expect(formatPnu("99999")).toBe("99999");
  });
});

describe("설명", () => {
  const text = (text: string) => ({ type: "text", text });
  const doc = {
    type: "doc",
    content: [
      {
        type: "paragraph",
        content: [text("넓은 마당"), text("과 창고"), { type: "hardBreak" }, text("크레인")],
      },
      { type: "paragraph" },
      { type: "paragraph", content: [text("즉시 입주")] },
    ],
  };

  it("조각은 잇고 줄 사이에는 준 것을 둔다", () => {
    expect(descriptionText(doc)).toBe("넓은 마당과 창고 크레인 즉시 입주");
    expect(descriptionText(doc, "\n")).toBe("넓은 마당과 창고\n크레인\n즉시 입주");
  });

  it("설명이 없으면 비어 있다", () => {
    expect(descriptionText(null)).toBe("");
    expect(descriptionText({})).toBe("");
  });
});
