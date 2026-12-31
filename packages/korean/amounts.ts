/** 1평 = 400/121 ㎡ (3.305785…), 그 역수. 근삿값을 따로 적지 않는다. */
const PYEONG_PER_M2 = 121 / 400;

/** 단위의 표기. 화면은 이 글자를 따로 적지 않는다. */
export const UNITS = { krw: "원", pyeong: "평", m2: "㎡" } as const;

const KRW_PARTS = [
  [1_000_000_000_000n, "조"],
  [100_000_000n, "억"],
  [10_000n, "만"],
] as const;

/** 형식을 만드는 값이 적는 값의 수십 배라, 한 번 만든 것을 다시 쓴다. */
const formats = new Map<string, Intl.NumberFormat>();
/** 천 단위 쉼표: "1,234,567". */
export function formatNumber(value: number | bigint, options?: Intl.NumberFormatOptions): string {
  const name = JSON.stringify(options) ?? "";
  const format = formats.get(name) ?? new Intl.NumberFormat("ko-KR", options);
  formats.set(name, format);
  return format.format(value);
}

/** 원 단위까지 그대로: 1조 5,000억원, 3억 4,567만 8,000원, 5,000만원. 100만원 미만은 800,000원. */
export function formatPriceKrw(won: number): string {
  let rest = BigInt(Math.round(won));
  if (rest < 1_000_000n) return `${formatNumber(rest)}${UNITS.krw}`;
  const parts: string[] = [];
  for (const [size, unit] of KRW_PARTS) {
    if (rest >= size) parts.push(`${formatNumber(rest / size)}${unit}`);
    rest %= size;
  }
  if (rest > 0n) parts.push(formatNumber(rest));
  return `${parts.join(" ")}${UNITS.krw}`;
}

/** 목록과 표의 값: 조·억·만으로 떨어지면 「원」을 뺀다. "38억 5,000만", "45만", "612,300원". */
export function formatPrice(won: number): string {
  if (won > 0 && won < 1_000_000 && won % 10_000 === 0) return `${won / 10_000}만`;
  return formatPriceKrw(won).replace(/(?<=[조억만])원$/, "");
}

/** 좁은 자리의 값: 1억부터 소수 한 자리까지. "38.5억", "1,850만". */
export function formatPriceShort(won: number): string {
  if (won < 100_000_000) return formatPrice(won);
  return `${formatNumber(won / 100_000_000, { maximumFractionDigits: 1 })}억`;
}

/** 원천이 만원으로 준 금액: 52300 → "5억 2,300만원", 8000 → "8,000만원". */
export function formatManwon(value: number): string {
  const eok = Math.floor(value / 10_000);
  const man = value % 10_000;
  const parts = [
    eok > 0 ? `${formatNumber(eok)}억` : "",
    man > 0 ? `${formatNumber(man)}만원` : "",
  ];
  const text = parts.filter(Boolean).join(" ");
  return text === "" ? "0원" : man > 0 ? text : `${text}원`;
}

export function m2ToPyeong(m2: number): number {
  return m2 * PYEONG_PER_M2;
}

/** "25.7평", 100평부터는 "121평" */
export function formatAreaPyeong(m2: number): string {
  const pyeong = m2ToPyeong(m2);
  // 99.96평은 한 자리로 맞추면 100평이다.
  const places = pyeong < 99.95 ? 1 : 0;
  const digits = { minimumFractionDigits: places, maximumFractionDigits: places };
  return `${formatNumber(pyeong, digits)}${UNITS.pyeong}`;
}

/** "84.97㎡": 소수 둘째 자리까지, 뒤의 0 은 뺀다. */
export function formatAreaM2(m2: number): string {
  return `${formatNumber(m2, { maximumFractionDigits: 2 })}${UNITS.m2}`;
}

/** 거리: "850m", 1km부터는 소수 한 자리까지 "1.2km". */
export function formatDistance(metres: number): string {
  if (metres < 1000) return `${formatNumber(metres)}m`;
  return `${formatNumber(metres / 1000, { maximumFractionDigits: 1 })}km`;
}

/** "3,305.5㎡ (1,000평)" */
export function formatArea(m2: number): string {
  return `${formatAreaM2(m2)} (${formatAreaPyeong(m2)})`;
}
