import {
  LISTING_FILTERS,
  type ListingFilterSpec,
  type ListingFilters,
  type RangeValue,
} from "@/lib/listings/filters";

/** 목록을 세우는 차례. 첫째가 처음의 차례라 주소에 적지 않아요. */
export const LISTING_SORTS = ["newest", "price_asc", "area_desc"] as const;
export type ListingSort = (typeof LISTING_SORTS)[number];

/** 지도가 보이는 자리. */
export interface Spot {
  readonly lat: number;
  readonly lon: number;
  readonly zoom: number;
}
/** 지도가 멈추는 가장 먼 곳과 가까운 곳. */
export const ZOOMS = { least: 7, most: 21 } as const;

/** 지도 화면의 주소가 말하는 것: 매물의 조건과 차례, 볼 것, 지도의 자리. 연 판(`p`)은 `usePanelStack` 의 것이에요. */
export interface Find {
  readonly filters: ListingFilters;
  readonly sort: ListingSort;
  readonly layer: "listing" | "complex";
  /** 주소에 없거나 틀리면 `null`. */
  readonly spot: Spot | null;
}

const number = (text: string) => (/^\d+(\.\d+)?$/.test(text) ? Number(text) : undefined);

function filterOf(spec: ListingFilterSpec, text: string): ListingFilters[string] | undefined {
  if (spec.op === "prefix") return /^\d{2,10}$/.test(text) ? text : undefined;
  if (spec.op === "eq") return spec.values?.find((value) => String(value) === text);
  if (spec.op === "in") {
    const picked = text
      .split(",")
      .filter((one) => (spec.values ? spec.values.includes(one) : /^[A-Za-z0-9]+$/.test(one)));
    return picked.length > 0 ? [...new Set(picked)] : undefined;
  }
  // 글로 된 범위(`last_trade_ym`)는 화면에 없어요.
  const ends = spec.type === "string" ? null : text.split("..");
  if (ends?.length !== 2) return undefined;
  const range = ends.map(number) as RangeValue;
  const [low, high] = range;
  const wrong = ends.some((end, at) => end !== "" && range[at] === undefined);
  if (wrong || (low === undefined && high === undefined)) return undefined;
  return low !== undefined && high !== undefined && low > high ? undefined : range;
}

function spotOf(text: string | null): Spot | null {
  const [lat, lon, zoom, ...more] = (text ?? "").split(",").map(number);
  if (lat === undefined || lon === undefined || zoom === undefined || more.length > 0) return null;
  if (lat < 32 || lat > 40 || lon < 123 || lon > 133) return null;
  return zoom < ZOOMS.least || zoom > ZOOMS.most ? null : { lat, lon, zoom };
}

/** 모르는 이름과 틀린 값은 없는 것으로 봐요. */
export function readFind(params: Pick<URLSearchParams, "get">): Find {
  const filters = LISTING_FILTERS.flatMap((spec) => {
    const text = params.get(spec.name);
    const value = text === null ? undefined : filterOf(spec, text);
    return value === undefined ? [] : [[spec.name, value] as const];
  });
  return {
    filters: Object.fromEntries(filters),
    sort: LISTING_SORTS.find((sort) => sort === params.get("sort")) ?? "newest",
    layer: params.get("layer") === "complex" ? "complex" : "listing",
    spot: spotOf(params.get("map")),
  };
}

const textOf = (value: ListingFilters[string], op: ListingFilterSpec["op"]) =>
  Array.isArray(value)
    ? value.map((one) => one ?? "").join(op === "range" ? ".." : ",")
    : String(value);

/** `now` 에서 `change` 만 바꾼 주소. 조건은 통째로 바꾸고, 처음의 것은 적지 않아요. */
export function writeFind(now: URLSearchParams, change: Partial<Find>): URLSearchParams {
  const next = new URLSearchParams(now);
  const put = (name: string, text: string | undefined) =>
    text === undefined ? next.delete(name) : next.set(name, text);
  const { filters, sort, layer, spot } = change;
  if (filters) {
    for (const { name, op } of LISTING_FILTERS) {
      const value = filters[name];
      put(name, value === undefined ? undefined : textOf(value, op));
    }
  }
  if (sort) put("sort", sort === "newest" ? undefined : sort);
  if (layer) put("layer", layer === "complex" ? layer : undefined);
  if (spot) {
    put("map", [spot.lat.toFixed(5), spot.lon.toFixed(5), String(+spot.zoom.toFixed(2))].join(","));
  }
  return next;
}
