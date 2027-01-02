import type { DealKind, TownDeals } from "@/lib/search/data-api";

/** 무엇의 넓이로 나눈 값인지. 통째로 판 것은 땅, 호실은 그 호실의 넓이다. */
export type Basis = TownDeals["years"][number]["whole_price"]["basis"];
/** 넓이로 나눌 수 있는 거래 하나: 이 땅의 것이든 동의 것이든. */
export type Sold = {
  readonly deal_date?: string | null | undefined;
  readonly deal_amount_10k_krw?: number | null | undefined;
  readonly land_area_m2?: number | null | undefined;
  readonly building_area_m2?: number | null | undefined;
  /** 땅과 건물을 통째로 팔았으면 「일반」, 한 호실이면 「집합」. */
  readonly building_type?: string | null | undefined;
  readonly share_dealing_type?: string | null | undefined;
};
/** 한 해의 가운데 값. */
export type YearPrice = {
  readonly at: number;
  /** 1㎡당 만원. */
  readonly value: number;
};
type Town = Pick<TownDeals, "years">;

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

/** 무엇의 값인지. `whole` 은 통째로 판 것을 땅이 아니라 건물 넓이로 나눈 것이다. */
const PRICES = {
  land: "whole_price",
  building: "unit_price",
  whole: "whole_price_by_building",
} as const;

/** 해마다의 가운데 값. 값을 낼 만큼 거래가 없던 해는 빠진다. */
export const pricesOf = ({ years }: Town, of: keyof typeof PRICES): YearPrice[] =>
  years.flatMap((year) => {
    const value = year[PRICES[of]].median_10k_krw_per_m2;
    return value == null ? [] : [{ at: year.year, value }];
  });

/** 해마다 값을 낼 수 있는 거래의 수. 없던 해는 빠진다. */
export const countsOf = (
  { years }: Town,
  basis: keyof typeof PRICES,
): { at: number; value: number }[] =>
  years
    .map((year) => ({ at: year.year, value: year[PRICES[basis]].deal_count }))
    .filter(({ value }) => value > 0);

type Priced = {
  readonly sold: TownDeals["deals"][number]["sold"];
  readonly basis?: Basis;
  /** 1㎡당 만원. 그 넓이를 모르면 없다. */
  readonly value?: number;
  /** 땅과 건물을 통째로 판 값을 건물 넓이로 나눈 것. 견주는 값은 늘 `value` 다. */
  readonly byBuilding?: number;
};

/**
 * 거래 하나가 무엇을 판 것이고 1㎡에 얼마였는지: 서버의 규칙(`deal-price.sql`)과 같다. 옛 필지 문서에는 값이 실려 있지 않아 여기서
 * 센다. 원천이 구분을 적지 않았으면 짐작하지 않는다.
 */
export function pricedOf(deal: Sold, kind: DealKind): Priced {
  const { building_type: type, deal_amount_10k_krw: amount } = deal;
  const share = deal.share_dealing_type === "지분";
  if (type !== "집합" && type !== "일반" && kind !== "land")
    return { sold: share ? "share" : "unknown" };
  const unit = type === "집합";
  const area = unit ? deal.building_area_m2 : deal.land_area_m2;
  const whole = !unit && kind !== "land" && deal.building_area_m2;
  return {
    sold: share ? "share" : unit ? "unit" : "whole",
    basis: unit ? "building" : "land",
    ...(amount && area && { value: amount / area }),
    ...(amount && whole && { byBuilding: amount / whole }),
  };
}

export const yearOf = ({ deal_date }: Sold): number => Number(deal_date?.slice(0, 4));

/** 가운데 값보다 몇 % 높은지. 낮으면 음수. */
export const percentOver = (value: number, middle: number): number =>
  Math.round((value / middle - 1) * 100);

type Against = Required<Pick<Priced, "basis" | "value">> &
  Pick<Priced, "byBuilding"> & { readonly percent?: number };

/**
 * 거래 하나의 넓이 값과, 통째로 판 공장이나 창고면 그해 동의 가운데 값보다 몇 % 높은지. 토지와 상가는 견주지 않는다: 길에 닿았는지나
 * 몇 층인지에 따라 몇 배씩 다르다. 호실도 같은 까닭으로 견주지 않는다: 같은 건물도 층에 따라 두 배까지 달라서, 그 차이가 비싸게 산
 * 것으로 읽힌다. 지분은 가운데 값에 들지 않는다.
 */
export function against(
  deal: Sold,
  kind: DealKind,
  town: Pick<TownDeals, "years"> | undefined,
): Against | undefined {
  const { sold, basis, value, byBuilding } = pricedOf(deal, kind);
  if (!basis || value === undefined) return undefined;
  const priced = { basis, value, ...(byBuilding && { byBuilding }) };
  const tall = (deal.building_area_m2 ?? 0) > TALL * (deal.land_area_m2 ?? 0);
  if (!town || kind !== "factory" || sold !== "whole" || tall) return priced;
  const middle = pricesOf(town, basis).find(({ at }) => at === yearOf(deal));
  return { ...priced, ...(middle && { percent: percentOver(value, middle.value) }) };
}
