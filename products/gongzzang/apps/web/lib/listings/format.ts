import { formatNumber, m2ToPyeong, UNITS } from "@perfectory/korean";

/** 훑어보는 목록의 면적, 소수 없이: "1,234㎡" 또는 "373평". */
export function formatAreaRound(m2: number, pyeong: boolean): string {
  const area = Math.round(pyeong ? m2ToPyeong(m2) : m2);
  return `${formatNumber(area)}${pyeong ? UNITS.pyeong : UNITS.m2}`;
}

/** 산업단지처럼 넓은 땅: "1.23㎢" 또는 "37만평". 작으면 `formatAreaRound` 그대로예요. */
export function formatAreaWide(m2: number, pyeong: boolean): string {
  if (m2 < 100_000) return formatAreaRound(m2, pyeong);
  if (pyeong) return `${formatNumber(Math.round(m2ToPyeong(m2) / 10_000))}만${UNITS.pyeong}`;
  return `${formatNumber(m2 / 1_000_000, { maximumFractionDigits: 2 })}㎢`;
}

/** 1㎡ 의 값을 3.3㎡(1평)의 값으로, 만원까지: "413만", "5.6만". */
export function formatPricePerPyeong(krwPerM2: number): string {
  const man = krwPerM2 / m2ToPyeong(1) / 10_000;
  return `${formatNumber(man, { maximumFractionDigits: man < 100 ? 1 : 0 })}만`;
}
