// 1평 = 400/121 ㎡ (3.305785…), 그 역수. 근삿값을 따로 적지 않는다 (SSOT 33).
const PYEONG_PER_M2 = 121 / 400;

// 한국 도메인 단위 표기 SSOT (한국 시장 한정 표준 — 영어 locale 추가 시 별도
// formatter 또는 locale switch 필요). 사용자 노출 단위는 본 const 외 다른 곳
// 에서 hardcode 금지.
const KRW_UNIT = "원";
const KRW_TRILLION = "조";
const KRW_HUNDRED_MILLION = "억";
const KRW_TEN_THOUSAND = "만";
const AREA_PYEONG = "평";
const AREA_M2 = "㎡";

const KRW_PARTS = [
  [1_000_000_000_000n, KRW_TRILLION],
  [100_000_000n, KRW_HUNDRED_MILLION],
  [10_000n, KRW_TEN_THOUSAND],
] as const;

/**
 * 한국 가격 표기, 원 단위까지 그대로 (1조 5,000억원 / 3억 4,567만 8,000원 / 5,000만원). 100만원 미만은 800,000원.
 */
export function formatPriceKrw(value: number): string {
  let rest = BigInt(Math.round(value));
  if (rest < 1_000_000n) return `${formatThousands(rest)}${KRW_UNIT}`;
  const parts: string[] = [];
  for (const [size, unit] of KRW_PARTS) {
    if (rest >= size) parts.push(`${formatThousands(rest / size)}${unit}`);
    rest %= size;
  }
  if (rest > 0n) parts.push(formatThousands(rest));
  return `${parts.join(" ")}${KRW_UNIT}`;
}

function formatThousands(n: bigint): string {
  return n.toLocaleString("ko-KR");
}

/** m² → 평 변환. */
export function m2ToPyeong(m2: number): number {
  return m2 * PYEONG_PER_M2;
}

/** "100.0평" 형식. */
export function formatAreaPyeong(m2: number): string {
  const pyeong = m2ToPyeong(m2).toLocaleString("ko-KR", {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });
  return `${pyeong}${AREA_PYEONG}`;
}

/** "84.97㎡" 형식: 소수 둘째 자리까지, 뒤의 0 은 뺀다. */
export function formatAreaM2(m2: number): string {
  return `${m2.toLocaleString("ko-KR", { maximumFractionDigits: 2 })}${AREA_M2}`;
}

/** 훑어보는 목록의 면적, 소수 없이: "1,234㎡" 또는 "373평". */
export function formatAreaRound(m2: number, pyeong: boolean): string {
  const area = Math.round(pyeong ? m2ToPyeong(m2) : m2);
  return `${area.toLocaleString("ko-KR")}${pyeong ? AREA_PYEONG : AREA_M2}`;
}

/** 산업단지처럼 넓은 땅: "1.23㎢" 또는 "37만평". 작으면 `formatAreaRound` 그대로예요. */
export function formatAreaWide(m2: number, pyeong: boolean): string {
  if (m2 < 100_000) return formatAreaRound(m2, pyeong);
  if (pyeong) {
    return `${Math.round(m2ToPyeong(m2) / 10_000).toLocaleString("ko-KR")}${KRW_TEN_THOUSAND}${AREA_PYEONG}`;
  }
  return `${(m2 / 1_000_000).toLocaleString("ko-KR", { maximumFractionDigits: 2 })}㎢`;
}

/** 1㎡ 의 값을 3.3㎡(1평)의 값으로, 만원까지. */
export function formatPricePerPyeong(krwPerM2: number): string {
  const man = krwPerM2 / PYEONG_PER_M2 / 10_000;
  return `${man.toLocaleString("ko-KR", { maximumFractionDigits: man < 100 ? 1 : 0 })}${KRW_TEN_THOUSAND}원`;
}

/** "3,305.5㎡ (999.9평)" 형식. */
export function formatArea(m2: number): string {
  return `${formatAreaM2(m2)} (${formatAreaPyeong(m2)})`;
}

/** 한국 도메인 단위 — caller 가 직접 표기할 때 사용 (예: '5,000 원 · 100 ㎡'). */
export const UNITS = {
  krw: KRW_UNIT,
  pyeong: AREA_PYEONG,
  m2: AREA_M2,
} as const;
