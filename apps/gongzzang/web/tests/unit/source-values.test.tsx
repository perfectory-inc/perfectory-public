import { createTranslator } from "next-intl";
import { describe, expect, it } from "vitest";
import { gasConnection } from "@/features/parcel/facts/energy/energy";
import { accuracyPercent } from "@/features/parcel/facts/real-transaction/real-transaction";
import { developmentStageLabel } from "@/lib/complexes/wire-values";
import koMessages from "@/lib/i18n/ko.json";
import { formatAreaM2, formatPriceKrw } from "@/lib/listings/format";

const complexValues = createTranslator({
  locale: "ko",
  messages: koMessages,
  namespace: "complexValues",
});
const stage = (code: string) => developmentStageLabel((key) => complexValues(key as never), code);
const gas = (usage: number | null) =>
  gasConnection({
    electricity_unit: "kWh",
    months: [
      {
        use_ym: "209907",
        electricity_usage: null,
        electricity_rows: 0,
        gas_usage: usage,
        gas_rows: 1,
      },
    ],
  });

// What the source says → what the screen writes. The screen neither lowers a price nor widens a claim.
describe.each([
  [
    "금액",
    formatPriceKrw,
    [
      [345_678_000, "3억 4,567만 8,000원"],
      [1_234_567_890_123, "1조 2,345억 6,789만 123원"],
      [1_500_000_000_000, "1조 5,000억원"],
      [8_500_000_000, "85억원"],
      [100_000_001, "1억 1원"],
      [50_000_000, "5,000만원"],
      [1_234_500, "123만 4,500원"],
      [800_000, "800,000원"],
      [0, "0원"],
    ],
  ],
  [
    "면적",
    formatAreaM2,
    [
      [84.97, "84.97㎡"],
      [84.5, "84.5㎡"],
      [0.4, "0.4㎡"],
      [3960, "3,960㎡"],
      [1234.567, "1,234.57㎡"],
    ],
  ],
  [
    "추정 정확도",
    accuracyPercent,
    [
      [0.9957, 99],
      [1, 99],
      [0.4571, 45],
      [null, null],
    ],
  ],
  [
    "가스 사용량",
    gas,
    [
      [12.5, { latestUseYm: "209907" }],
      [0, null],
      [null, null],
    ],
  ],
  [
    "산업단지 조성 단계",
    stage,
    [
      ["site_completed", "조성완료"],
      ["site_in_progress", "조성중"],
      ["preparing", "준비중"],
      ["compensating", "보상중"],
      ["a_later_stage", "a_later_stage"],
    ],
  ],
] as [string, (value: never) => unknown, [unknown, unknown][]][])("%s", (_name, shown, pairs) => {
  it.each(pairs)("%s → %s", (source, screen) => {
    expect(shown(source as never)).toEqual(screen);
  });
});
