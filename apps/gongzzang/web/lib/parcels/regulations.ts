import type { Regulation } from "@/lib/api/parcels";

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

/** 포함, then 저촉, then 접함; a code the source has not told us comes last. */
const INCLUSIONS = ["1", "2", "3"];

const placeIn = (order: readonly string[], matches: (item: string) => boolean): number => {
  const at = order.findIndex(matches);
  return at === -1 ? order.length : at;
};

/** The parcel's regulations in the order they are read, cut where the rest is folded. None is left out. */
export function regulationsInOrder(regulations: readonly Regulation[]): {
  first: Regulation[];
  more: Regulation[];
} {
  const inclusion = (one: Regulation) => placeIn(INCLUSIONS, (code) => code === one.inclusion_code);
  const factory = (one: Regulation) =>
    placeIn(FACTORY_FIRST, (prefix) => one.zone_code.startsWith(prefix));
  const ordered = [...regulations].sort(
    (a, b) => inclusion(a) - inclusion(b) || factory(a) - factory(b),
  );
  return { first: ordered.slice(0, FIRST), more: ordered.slice(FIRST) };
}
