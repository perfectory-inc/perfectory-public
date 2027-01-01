import type { SectionOf } from "./parcel";

export type Regulation = SectionOf<"land_use_plan">["regulations"][number];

/** How many regulations stand before 「N개 더 보기」: nine parcels in ten hold no more. */
const FIRST = 8;

/**
 * What decides whether a factory can stand, first: 토지이용계획 codes by their beginning. Everything else keeps the
 * order the source document gives.
 */
const FACTORY_FIRST = [
  "UHA", // 산업단지
  "UQQ600", // 토지거래계약에관한허가구역
  "UDV", // 개발제한구역
  "UEA", // 농업진흥지역
  "UFM", // 산지
  "UM1", // 공장설립제한지역
  "UM2", // 공장설립승인지역
  "UMI", // 상수원보호구역
  "UNE", // 군사기지 및 군사시설 보호구역
  "UQQ3", // 지구단위계획구역
  "UQQ902", // 성장관리계획구역
];

/** That the parcel lies inside one. */
const INSIDE = "포함";
/** A word the source has not told us comes last. */
const INCLUSIONS = [INSIDE, "저촉", "접함"];

/** How a regulation touches the parcel, in the source's word; that the parcel lies inside it goes unsaid. */
export const touchOf = ({ inclusion }: Regulation): string | undefined =>
  inclusion && inclusion !== INSIDE ? inclusion : undefined;

const placeIn = (order: readonly string[], matches: (item: string) => boolean): number => {
  const at = order.findIndex(matches);
  return at === -1 ? order.length : at;
};

/** The parcel's regulations in the order they are read, cut where the rest is folded. None is left out. */
export function regulationsInOrder(regulations: readonly Regulation[]): {
  first: Regulation[];
  more: Regulation[];
} {
  const inclusion = (one: Regulation) => placeIn(INCLUSIONS, (word) => word === one.inclusion);
  const factory = (one: Regulation) =>
    placeIn(FACTORY_FIRST, (prefix) => one.zone_code.startsWith(prefix));
  const ordered = [...regulations].sort(
    (a, b) => inclusion(a) - inclusion(b) || factory(a) - factory(b),
  );
  return { first: ordered.slice(0, FIRST), more: ordered.slice(FIRST) };
}
