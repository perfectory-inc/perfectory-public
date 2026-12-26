import { formatPriceShort } from "@perfectory/korean";
import { formatPricePerPyeong } from "@/lib/listings/format";
import type { DealTag, PriceTag } from "@/lib/map/deal-images";
import type { DealCell, DealKind, DealRegions, ZoneGroup } from "@/lib/search/data-api";

/** 고를 수 있는 실거래의 종류. */
export const DEAL_KINDS = ["factory", "land", "commercial"] as const satisfies readonly DealKind[];
/** 거래한 때: 올해, 요즘 세 해, 요즘 열 해, 모두. */
export const SINCE = ["all", "10", "3", "1"] as const;
export type Since = (typeof SINCE)[number];
/** 지도에 적는 값: 거래한 값 그대로이거나 3.3㎡당. */
export const PER = ["total", "area"] as const;

/** 지도에 겹쳐 볼 실거래. 종류를 하나도 고르지 않았으면 꺼진 것이에요. */
export interface DealsOnMap {
  readonly kinds: readonly DealKind[];
  readonly per: (typeof PER)[number];
  readonly since: Since;
}

/** 지도에 적는 말. */
export interface DealWords {
  readonly kind: (kind: DealKind) => string;
  /** 무엇을 팔았는지. 통째로 판 것은 말하지 않는다. */
  readonly sold: (sold: DealCell["deals"]["sold"][number]) => string;
  readonly count: (count: number) => string;
  /** 토지의 값이 어느 용도지역의 것인지. */
  readonly zone: (zone: ZoneGroup) => string;
  /** 통째로 판 것의 3.3㎡당 값이 무엇으로 나눈 것인지. */
  readonly land: string;
  readonly perArea: string;
  readonly lastYear: string;
  readonly guessed: string;
}

/** 지도의 한 자리에 적을 것. 앞의 것이 먼저 자리를 잡는다. */
export interface DealSpot {
  readonly id: string;
  readonly at: readonly [lon: number, lat: number];
  /** 보이는 곳에 있을 때에만 셈한다: 빽빽한 곳에는 수천 땅이 있고, 적을 자리는 수십이다. */
  readonly tag: () => DealTag;
}

const perPyeong = (price: number) => formatPricePerPyeong(price * 10_000);
const joined = (...words: (string | false | undefined)[]) => words.filter(Boolean).join(" ");

/** 세 해 안, 열 해 안, 그 앞. */
function ageOf(year: number, now: number): PriceTag["age"] {
  if (now - year < 3) return 0;
  return now - year < 10 ? 1 : 2;
}

type Deals = DealCell["deals"];
/** 고른 종류와 때의 거래인지. */
const chosenIn =
  (deals: Deals, { kinds, since }: DealsOnMap, now: number) =>
  (at: number) => {
    const [kind, day] = [deals.kind[at], deals.deal_date[at]];
    if (!kind || !day || !kinds.includes(kind)) return false;
    return since === "all" || Number(day.slice(0, 4)) > now - Number(since);
  };

/** 필지의 거래 하나와, 고른 거래가 모두 몇인지. */
interface Newest {
  readonly id: string;
  readonly at: DealSpot["at"];
  readonly deals: Deals;
  readonly deal: number;
  readonly count: number;
  readonly day: string;
}

/** 거래 하나를 적는 법. */
function tagOf(
  { deals, deal, count, day }: Newest,
  { kinds, per }: DealsOnMap,
  words: DealWords,
  now: number,
): PriceTag {
  const [kind, sold, guessed] = [deals.kind[deal], deals.sold[deal], deals.estimated[deal]];
  const price = (per === "area" ? deals.price_10k_krw_per_m2 : deals.amount_10k_krw)[deal] ?? 0;
  const month = joined(day.slice(2, 7).replace("-", "."), guessed === true && words.guessed);
  return {
    what: joined(
      kinds.length > 1 && kind && words.kind(kind),
      sold && (words.sold(sold) || (per === "area" && words.land)),
    ),
    value: per === "area" ? perPyeong(price) : formatPriceShort(price * 10_000),
    below: count > 1 ? `${month} · ${words.count(count)}` : month,
    guessed: guessed === true,
    age: ageOf(Number(day.slice(0, 4)), now),
  };
}

/** 칸 하나의 필지마다, 거르고 남은 것 가운데 고른 값이 있는 가장 새 거래. */
function newestIn({ parcels, deals }: DealCell, asked: DealsOnMap, now: number): Newest[] {
  const chosen = chosenIn(deals, asked, now);
  const prices = asked.per === "area" ? deals.price_10k_krw_per_m2 : deals.amount_10k_krw;
  const found: Newest[] = [];
  let next = 0;
  parcels.pnu.forEach((id, i) => {
    const first = next;
    next += parcels.deal_count[i] ?? 0;
    let [deal, count] = [-1, 0];
    for (let at = first; at < next; at++) {
      if (!chosen(at)) continue;
      count++;
      // 필지 안에서는 새 거래가 먼저 온다.
      if (deal < 0 && prices[at] != null) deal = at;
    }
    const [lon, lat, day] = [parcels.lon[i], parcels.lat[i], deals.deal_date[deal]];
    if (!day || lon === undefined || lat === undefined) return;
    found.push({ id, at: [lon, lat], deals, deal, count, day });
  });
  return found;
}

/** 필지마다, 거르고 남은 것 가운데 가장 새 거래 하나. 새 거래가 앞에 온다. */
export function parcelSpots(
  cells: readonly DealCell[],
  asked: DealsOnMap,
  words: DealWords,
  now: number,
): DealSpot[] {
  const found = cells.flatMap((cell) => newestIn(cell, asked, now));
  found.sort((one, other) => (one.day < other.day ? 1 : -1));
  return found.map((one) => ({
    id: one.id,
    at: one.at,
    tag: () => tagOf(one, asked, words, now),
  }));
}

type Region = DealRegions["regions"][number];
/**
 * 통째와 호실 가운데 거래가 많은 쪽의 가운데 값. 둘을 섞지 않고, 다섯 건이 안 되면 없다. 토지의 값은 거래가
 * 가장 많은 용도지역 하나의 것이고, 그 이름 없이는 말하지 않는다: 용도지역마다 몇 배씩 다르다.
 */
export function priceOfRegion(kind: DealKind, region: Region) {
  const { whole_price, whole_price_by_building, unit_price, zone } = region;
  if (kind === "land" && !zone) return undefined;
  const [most] = [whole_price, unit_price]
    .filter((price) => price.median_10k_krw_per_m2 != null)
    .sort((one, other) => other.deal_count - one.deal_count);
  const whole = most === whole_price;
  const built = whole ? whole_price_by_building.median_10k_krw_per_m2 : undefined;
  return (
    most && {
      sold: whole ? ("whole" as const) : ("unit" as const),
      value: perPyeong(most.median_10k_krw_per_m2 ?? 0),
      count: most.deal_count,
      ...(kind === "land" && zone && { zone }),
      // 통째로 판 공장·상가는 같은 거래를 건물 넓이로 나눈 값도 함께 말한다.
      ...(built != null && { byBuilding: perPyeong(built) }),
    }
  );
}

/** 시·군·구나 동마다 최근 1년의 가운데 값과 거래 수. 종류가 여럿이면 종류마다 한 줄이다. 거래가 많은 곳이 앞에 온다. */
export function regionSpots(answers: readonly DealRegions[], words: DealWords): DealSpot[] {
  const places = new Map<string, { place: Region; of: [DealKind, Region][] }>();
  for (const { kind, regions } of answers) {
    for (const region of regions) {
      const known = places.get(region.code) ?? { place: region, of: [] };
      known.of.push([kind, region]);
      places.set(region.code, known);
    }
  }
  const countOf = ({ of }: { of: [DealKind, Region][] }) =>
    of.reduce((sum, [, { deal_count }]) => sum + deal_count, 0);
  const line = ([of, region]: [DealKind, Region], kind = "") => {
    const price = priceOfRegion(of, region);
    return {
      what: joined(
        kind,
        price?.zone && words.zone(price.zone),
        price && (words.sold(price.sold) || words.land),
      ),
      value: price?.value,
      count: words.count(price?.zone ? price.count : region.deal_count),
    };
  };
  const tagOfRegion = ({ place: { name }, of }: { place: Region; of: [DealKind, Region][] }) => {
    const only = answers.length === 1 ? of[0] : undefined;
    if (!only) {
      const rows = of.map((one) => {
        const { what, value, count } = line(one, words.kind(one[0]));
        return [what, value ?? "", count] as const;
      });
      return { name: `${name} · ${words.perArea}`, rows };
    }
    const { what, value, count } = line(only);
    return value
      ? { what: name, value, below: joined(what, `${words.perArea} · ${count}`), age: 0 as const }
      : { what: name, value: count, below: words.lastYear, age: 0 as const };
  };
  return [...places.values()]
    .sort((one, other) => countOf(other) - countOf(one))
    .flatMap((region): DealSpot[] => {
      const { code, lat, lon } = region.place;
      if (lat == null || lon == null) return [];
      return [{ id: code, at: [lon, lat], tag: () => tagOfRegion(region) }];
    });
}

/**
 * 리를 거느린 읍·면인지.
 * shortcut: 거래를 묻는 길이 읍·면 전체를 답하지 못해 판을 열지 않는다, 답하게 되면 지운다.
 */
export const hasVillages = (name: string | undefined): boolean => /[읍면]$/.test(name ?? "");

/** 거래는 있는데 땅마다 놓인 것이 아직 하나도 없는 종류. */
export const unplacedKinds = (answers: readonly DealRegions[]): DealKind[] =>
  answers
    .filter(({ regions }) => regions.length > 0 && regions.every((one) => !one.placed_deal_count))
    .map(({ kind }) => kind);
