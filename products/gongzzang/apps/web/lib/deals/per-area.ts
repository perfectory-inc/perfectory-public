import type { FactoryDeals } from "@/lib/search/data-api";

/** 무엇의 넓이로 나눈 값인지. */
export type Basis = "land" | "building";
/** 넓이로 나눌 수 있는 거래 하나: 이 땅의 것이든 동의 것이든. */
export type Sold = {
  readonly deal_date?: string | null | undefined;
  readonly deal_amount_10k_krw?: number | null | undefined;
  readonly land_area_m2?: number | null | undefined;
  readonly building_area_m2?: number | null | undefined;
};
/** 한 해의 가운데 값. */
export type YearPrice = {
  readonly at: number;
  /** 1㎡당 만원. */
  readonly value: number;
  readonly count: number;
  /** 거래가 적어 값이 튀는 해. */
  readonly faint: boolean;
};

/** 한 해의 거래가 이보다 적으면 가운데 값이 튄다. */
const FEW = 5;
/**
 * 건물이 땅의 몇 배를 넘으면 견주지 않는다. 공장 68건을 견주어 보니 2배가 넘는 것도 땅으로 나누면 가운데 값의 10% 안팎이고
 * 건물로 나누면 절반이 됐다. 3배를 넘는 둘만 크게 튀었다(2026-12).
 */
const TALL = 3;
/** 공장·창고 실거래가 공개된 첫 해: `rt-molit-real-transaction.contract.json` 의 `first_month`. 그 앞은 거래가 없던 것이 아니다. */
export const OPENED = 2006;
/** 한 줄에 이름을 다 적는 동은 이만큼까지다. */
const NAMED = 3;

/** 그 동들의 이름. 많으면 첫 이름과 몇 곳인지만 적을 수 있게 가른다. */
export function townsOf({ regions }: Pick<FactoryDeals, "regions">) {
  const names = [...new Set(regions.flatMap(({ name }) => name?.split(" ").at(-1) ?? []))];
  const kind = names.every((name) => name.endsWith("동")) ? "dong" : "mixed";
  return { names, kind, many: names.length > NAMED } as const;
}

export const pricesOf = ({ years }: Pick<FactoryDeals, "years">, basis: Basis): YearPrice[] =>
  years.flatMap((year) => {
    const value =
      basis === "land" ? year.land_price_per_m2_10k_krw : year.building_price_per_m2_10k_krw;
    const count = basis === "land" ? year.land_deal_count : year.deal_count;
    return value == null ? [] : [{ at: year.year, value, count, faint: count < FEW }];
  });

/** 1㎡당 만원. 넓이나 값을 모르면 없다. */
export function perM2(
  { deal_amount_10k_krw: amount, land_area_m2: land, building_area_m2: building }: Sold,
  basis: Basis,
): number | undefined {
  const area = basis === "land" ? land : building;
  return amount && area ? amount / area : undefined;
}

export const yearOf = ({ deal_date }: Sold): number => Number(deal_date?.slice(0, 4));

/** 가운데 값보다 몇 % 높은지. 낮으면 음수. */
export const percentOver = (value: number, middle: number): number =>
  Math.round((value / middle - 1) * 100);

/**
 * 거래 하나의 넓이 값과, 그해 동의 가운데 값보다 몇 % 높은지. 호실처럼 땅이 없는 거래는 견주지 않는다: 같은 건물도 층에 따라 두 배까지
 * 달라서, 그 차이가 비싸게 산 것으로 읽힌다.
 */
export function against(
  deal: Sold,
  town: Pick<FactoryDeals, "years"> | undefined,
): { readonly basis: Basis; readonly value: number; readonly percent?: number } | undefined {
  const basis = deal.land_area_m2 ? "land" : "building";
  const value = perM2(deal, basis);
  if (value === undefined) return undefined;
  const tall = (deal.building_area_m2 ?? 0) > TALL * (deal.land_area_m2 ?? 0);
  if (!town || basis === "building" || tall) return { basis, value };
  const middle = pricesOf(town, basis).find(({ at }) => at === yearOf(deal));
  if (!middle || middle.faint) return { basis, value };
  return { basis, value, percent: percentOver(value, middle.value) };
}
