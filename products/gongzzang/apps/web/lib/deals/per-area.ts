import type { TownDeals } from "@/lib/search/data-api";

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
};
type Town = Pick<TownDeals, "years">;

/** 건물의 한 호실만 판 거래인지. */
export const isUnit = ({ building_type }: Pick<TownDeals["deals"][number], "building_type">) =>
  building_type === "집합";

/**
 * 건물이 땅의 몇 배를 넘으면 견주지 않는다. 공장 68건을 견주어 보니 2배가 넘는 것도 땅으로 나누면 가운데 값의 10% 안팎이고
 * 건물로 나누면 절반이 됐다. 3배를 넘는 둘만 크게 튀었다(2026-12).
 */
const TALL = 3;
/** 공장·창고, 토지, 상가·업무 실거래가 공개된 첫 해: `rt-molit-real-transaction.contract.json` 의 `first_month`. 그 앞은 거래가 없던 것이 아니다. */
export const OPENED = 2006;
/** 한 줄에 이름을 다 적는 동은 이만큼까지다. */
const NAMED = 3;

/** 그 동들의 이름. 많으면 첫 이름과 몇 곳인지만 적을 수 있게 가른다. */
export function townsOf({ regions }: Pick<TownDeals, "regions">) {
  const names = [...new Set(regions.flatMap(({ name }) => name?.split(" ").at(-1) ?? []))];
  const kind = names.every((name) => name.endsWith("동")) ? "dong" : "mixed";
  return { names, kind, many: names.length > NAMED } as const;
}

/** 단지 안의 거래만 센 것으로 바꾼 답. 용도지역마다의 값은 동의 것이라 비운다. 서버가 안의 것을 모르면 없다. */
export function insideOf(deals: TownDeals): TownDeals | undefined {
  const { inside, zones } = deals;
  if (!inside) return undefined;
  return { ...deals, years: inside.years, deals: inside.deals, zones: { ...zones, groups: [] } };
}
/** 동 전체의 답. 이것과 `insideOf` 를 지난 답은 `inside` 가 있는지로 어디의 것인지 말한다. */
export const wholeOf = (deals: TownDeals): TownDeals => ({ ...deals, inside: null });
export type Place = "inside" | "town";
export const placeOf = ({ inside }: Pick<TownDeals, "inside">): Place =>
  inside ? "inside" : "town";

const priceIn = (year: Town["years"][number], basis: Basis) =>
  basis === "land" ? year.land_price : year.building_price;

/** 해마다의 가운데 값. 값을 낼 만큼 거래가 없던 해는 빠진다. */
export const pricesOf = ({ years }: Town, basis: Basis): YearPrice[] =>
  years.flatMap((year) => {
    const value = priceIn(year, basis).median_10k_krw_per_m2;
    return value == null ? [] : [{ at: year.year, value }];
  });

/** 해마다 그 넓이를 아는 거래의 수. 없던 해는 빠진다. */
export const countsOf = ({ years }: Town, basis: Basis): { at: number; value: number }[] =>
  years
    .map((year) => ({ at: year.year, value: priceIn(year, basis).deal_count }))
    .filter(({ value }) => value > 0);

const total = (of: { value: number }[]) => of.reduce((sum, { value }) => sum + value, 0);
/** 건물 넓이를 아는 거래 가운데 호실이 얼마나 되는지, 절반이 안 되면 없다. 원천은 땅 넓이를 호실에만 비워 준다. */
export function unitsOf(town: Town): "all" | "most" | undefined {
  const all = total(countsOf(town, "building"));
  const whole = total(countsOf(town, "land"));
  if (all === 0 || whole * 2 > all) return undefined;
  return whole === 0 ? "all" : "most";
}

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
 * 거래 하나의 넓이 값과, 공장이나 창고면 그해 동의 가운데 값보다 몇 % 높은지. 토지와 상가는 견주지 않는다: 길에 닿았는지나 몇 층인지에
 * 따라 몇 배씩 다르다. 호실처럼 땅이 없는 거래도 같은 까닭으로 견주지 않는다: 같은 건물도 층에 따라 두 배까지 달라서, 그 차이가 비싸게
 * 산 것으로 읽힌다.
 */
export function against(
  deal: Sold,
  town: Pick<TownDeals, "kind" | "years"> | undefined,
): { readonly basis: Basis; readonly value: number; readonly percent?: number } | undefined {
  const basis = deal.land_area_m2 ? "land" : "building";
  const value = perM2(deal, basis);
  if (value === undefined) return undefined;
  const tall = (deal.building_area_m2 ?? 0) > TALL * (deal.land_area_m2 ?? 0);
  if (town?.kind !== "factory" || basis === "building" || tall) return { basis, value };
  const middle = pricesOf(town, basis).find(({ at }) => at === yearOf(deal));
  return { basis, value, ...(middle && { percent: percentOver(value, middle.value) }) };
}
