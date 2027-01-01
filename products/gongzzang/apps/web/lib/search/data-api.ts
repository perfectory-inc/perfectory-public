import type { components } from "@/lib/api/foundation-data.generated";
import { publicRead, ReadError } from "@/lib/http/public-read";
import {
  LAKEHOUSE_COMPLEX_ID_PATTERN,
  PARCEL_NAME_PATTERN,
  PNU_PATTERN,
} from "@/lib/identity/patterns";
import type { PanelStackEntry } from "@/lib/panel/types";
import platformHosts from "@/lib/platform-hosts.json";
import { env } from "@/lib/public-env";

// The platform's data API, area 1: text search and places, typed from its OpenAPI document
// (pnpm api:generate), read through the API edge like the listings.
export type SearchResponse = components["schemas"]["SearchResponse"];
type FactoryRegister = components["schemas"]["FactoryRegister"];
export type NameHit = components["schemas"]["NameHit"];
export type LotHit = components["schemas"]["LotHit"];
export type Place = components["schemas"]["Place"];
export type BuildingSites = components["schemas"]["BuildingSites"];
export type Nearby = components["schemas"]["Nearby"];
export type TownDeals = components["schemas"]["DealsResponse"];
/** What the 시군구 or the 읍면동 of the country sold for in the last year, and what sold on the parcels of a square of the map. */
export type DealRegions = components["schemas"]["DealRegionsResponse"];
export type DealCell = components["schemas"]["DealCell"];
/** What was sold: a factory or a warehouse, land alone, or a shop, an office or another building for business. */
export type DealKind = TownDeals["kind"];
/** The zonings that are priced alike, as one. */
export type ZoneGroup = TownDeals["zones"]["groups"][number]["zone"];

/** Whether the data API runs (the platform contract's task count): until it does, nothing asks it. */
export const DATA_API_SERVING: boolean = platformHosts.serving.data_api;

const base = () => env.NEXT_PUBLIC_PLATFORM_API_BASE_URL;

/** How long typing must pause before the search is asked. */
export const SEARCH_PAUSE_MS = 150;

/** A letter still being typed after whole syllables ("가상ㄷ"). Initials alone ("ㄱㅅㄷ") are a search. */
export const isUnfinished = (typed: string): boolean => /[가-힣].*[ㄱ-ㅎㅏ-ㅣ]$/.test(typed);

/** The names and lot-number parcels `q` finds. */
export async function fetchSearch(q: string, signal?: AbortSignal): Promise<SearchResponse> {
  const url = new URL(`${base()}/v1/search`);
  url.searchParams.set("q", q);
  const response = await publicRead(url, { signal, headers: { accept: "application/json" } });
  if (!response.ok) throw new ReadError("search", response.status);
  return (await response.json()) as SearchResponse;
}

/** What the data API answers at `/v1/<path>`, whose shape its OpenAPI document gives. */
export async function readData<T>(path: string, signal: AbortSignal | undefined): Promise<T> {
  const url = new URL(`${base()}/v1/${path}`);
  const response = await publicRead(url, { signal, headers: { accept: "application/json" } });
  if (!response.ok) throw new ReadError(url.pathname, response.status);
  return response.json();
}

/** The same of what may not be there: null where the API knows none of that name, which is an answer and not a failure. */
export const findData = <T>(path: string, signal: AbortSignal | undefined): Promise<T | null> =>
  readData<T>(path, signal).catch((error: unknown) => {
    if (error instanceof ReadError && error.status === 404) return null;
    throw error;
  });

/** The place a parcel is called by: its own id, or a number it has or had. Null when there is none. */
export const fetchPlace = (name: string, signal?: AbortSignal): Promise<Place | null> =>
  findData(
    PNU_PATTERN.test(name) ? `places:lookup?pnu=${name}` : `places/${encodeURIComponent(name)}`,
    signal,
  );

/** The parcel on the spot today of one that ended: another land, by its place. */
export const standingAt = ({ place_id, now_at }: Place): string | undefined =>
  now_at && now_at !== place_id ? now_at : undefined;

/** The land of the buildings on a parcel: their registers' 대지 and 부속지번, each with its area. */
export const fetchBuildingSites = (
  place_id: string,
  signal?: AbortSignal,
): Promise<BuildingSites> =>
  readData(`places/${encodeURIComponent(place_id)}/building-sites`, signal);

/** What is near a parcel; with `reach_m`, the stores within that many metres alone. */
export function fetchNearby(
  place_id: string,
  reach_m?: number,
  signal?: AbortSignal,
): Promise<Nearby> {
  const reach = reach_m === undefined ? "" : `?store_reach_m=${reach_m}`;
  return readData(`places/${encodeURIComponent(place_id)}/nearby${reach}`, signal);
}

/** How many complexes one question may name. */
const COMPLEXES_ASKED = 100;

/** Where deals are asked of: the 법정동 these complexes stand in, the one this parcel is in, or the 읍면동 of an 8-digit code. */
export type DealsWhere =
  | { readonly complexes: readonly string[] }
  | { readonly pnu: string }
  | { readonly dong: string };

/** Which deals are asked for. The zoning is of land: `zone`, or the parcel's own words for it, which the server groups. */
export type DealsAsked = {
  readonly kind: DealKind;
  readonly zone?: ZoneGroup | undefined;
  readonly land_use?: string | undefined;
};

/** What one kind sold for in whole 법정동: not in the complexes, or on the parcel, alone. */
export async function fetchTownDeals(
  where: DealsWhere,
  asked: DealsAsked,
  signal?: AbortSignal,
): Promise<TownDeals> {
  const url = new URL(`${base()}/v1/deals`);
  for (const [name, value] of Object.entries(asked)) if (value) url.searchParams.set(name, value);
  if ("pnu" in where) url.searchParams.set("legal_dong_code", where.pnu.slice(0, 10));
  else if ("dong" in where) url.searchParams.set("legal_dong_code", where.dong.padEnd(10, "0"));
  else url.searchParams.set("complex_ids", where.complexes.slice(0, COMPLEXES_ASKED).join(","));
  return readData(`deals${url.search}`, signal);
}

/** Every region of the country with a deal of `kind` in the last year held. */
export const fetchDealRegions = (
  kind: DealKind,
  level: DealRegions["level"],
  signal?: AbortSignal,
): Promise<DealRegions> => readData(`deals/regions?kind=${kind}&level=${level}`, signal);

/** The deals on the parcels of the square `x/y` of the map at zoom 14: of every kind and year, for the screen to filter. */
export const fetchDealCell = (square: string, signal?: AbortSignal): Promise<DealCell> =>
  readData(`deals/cells/14/${square}`, signal);

/** A factory the map cannot show, as its register writes it. */
export type Unplaced = FactoryRegister & { readonly name: string };

/** What choosing a result does: open a panel, move the map, or say what the register does. `pnu` is the parcel's number, when it stands. */
export type HitTarget =
  | { panel: PanelStackEntry; at?: { lat: number; lon: number }; pnu?: string }
  | { focus: { lat: number; lon: number } }
  | { unplaced: Unplaced }
  | null;

/** A parcel's panel, by its place, which its number may leave; by the number while the registry has no place of it. */
export function parcelPanel(of: {
  place_id?: string | null;
  pnu?: string;
}): PanelStackEntry | null {
  const id = [of.place_id, of.pnu].find((name) => name && PARCEL_NAME_PATTERN.test(name));
  return id ? { kind: "parcel", id, view: "summary" } : null;
}

/** The parcels a lot number names, and those that ended under it where another stands today. */
export const lotsFound = ({ lots, ended_lots }: SearchResponse): LotHit[] => [
  ...lots,
  ...ended_lots.filter(({ now_at }) => now_at),
];

export function lotTarget(hit: LotHit): HitTarget {
  const panel = parcelPanel(hit);
  return panel && { panel, ...(!hit.now_at && { pnu: hit.pnu }) };
}

/** Where a complex stands, told by the search that found it or asked for by the map (`lib/map/use-opened-parcel.ts`). */
export const complexPointKey = (id: string) => ["map", "complex-point", id] as const;

/** A complex opens its panel, and the map goes to it; a name on a parcel opens the parcel; any other name moves the map to it, or, a factory without a place, says what its register does. */
export function nameTarget(hit: NameHit): HitTarget {
  const at = hit.lat != null && hit.lon != null ? { lat: hit.lat, lon: hit.lon } : null;
  if (hit.complex_id && LAKEHOUSE_COMPLEX_ID_PATTERN.test(hit.complex_id)) {
    const panel = { kind: "complex", id: hit.complex_id, view: "summary" } as const;
    return { panel, ...(at && { at }) };
  }
  const panel = parcelPanel(hit);
  if (panel) return { panel };
  if (at) return { focus: at };
  return hit.register ? { unplaced: { ...hit.register, name: hit.name } } : null;
}
