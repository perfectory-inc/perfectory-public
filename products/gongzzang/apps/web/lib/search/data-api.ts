import type { components } from "@/lib/api/foundation-data.generated";
import { publicRead } from "@/lib/http/public-read";
import { LAKEHOUSE_COMPLEX_ID_PATTERN, PNU_PATTERN } from "@/lib/identity/patterns";
import type { PanelStackEntry } from "@/lib/panel/types";
import platformHosts from "@/lib/platform-hosts.json";
import { env } from "@/lib/public-env";

// The platform's data API, area 1: text search and places, typed from its OpenAPI document
// (pnpm api:generate), read through the API edge like the listings.
/** What the factory register says of a factory whose place is not found. shortcut: written by hand, drop it once the API's document has `register`. */
type FactoryRegister = {
  address?: string | null;
  complex_name?: string | null;
  products?: string | null;
};
export type NameHit = components["schemas"]["NameHit"] & { register?: FactoryRegister | null };
export type LotHit = components["schemas"]["LotHit"];
export type SearchResponse = components["schemas"]["SearchResponse"];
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
  if (!response.ok) throw new Error(`search failed: ${response.status}`);
  return (await response.json()) as SearchResponse;
}

async function readPlace<T>(path: string, signal: AbortSignal | undefined): Promise<T> {
  const response = await publicRead(`${base()}/v1/places${path}`, {
    signal,
    headers: { accept: "application/json" },
  });
  if (!response.ok) throw new Error(`place read failed: ${response.status}`);
  return response.json();
}

/** One place: its current code (a parcel's PNU) among the rest. */
export const fetchPlace = (placeId: string, signal?: AbortSignal): Promise<Place> =>
  readPlace(`/${encodeURIComponent(placeId)}`, signal);

/** The place of the parcel `pnu`: the lookup sends on to it. */
export const fetchParcelPlace = (pnu: string, signal?: AbortSignal): Promise<Place> =>
  readPlace(`:lookup?pnu=${encodeURIComponent(pnu)}`, signal);

/** The land of the buildings on the parcel `pnu`: their registers' 대지 and 부속지번, each with its area. */
export async function fetchBuildingSites(
  pnu: string,
  signal?: AbortSignal,
): Promise<BuildingSites> {
  const { place_id } = await fetchParcelPlace(pnu, signal);
  return readPlace(`/${encodeURIComponent(place_id)}/building-sites`, signal);
}

/** What is near the parcel `pnu`; with `reach_m`, the stores within that many metres alone. */
export async function fetchNearby(
  pnu: string,
  reach_m?: number,
  signal?: AbortSignal,
): Promise<Nearby> {
  const { place_id } = await fetchParcelPlace(pnu, signal);
  const reach = reach_m === undefined ? "" : `?store_reach_m=${reach_m}`;
  return readPlace(`/${encodeURIComponent(place_id)}/nearby${reach}`, signal);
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
  return readMap(`deals${url.search}`, signal);
}

/** What the map draws did not come. `503`: it is not there yet, which is no answer of none. */
export class MapReadError extends Error {
  constructor(
    path: string,
    readonly status: number,
  ) {
    super(`${path} failed: ${status}`);
  }
}

async function readMap<T>(path: string, signal: AbortSignal | undefined): Promise<T> {
  const url = new URL(`${base()}/v1/${path}`);
  const response = await publicRead(url, { signal, headers: { accept: "application/json" } });
  if (!response.ok) throw new MapReadError(url.pathname, response.status);
  return response.json();
}

/** Every region of the country with a deal of `kind` in the last year held. */
export const fetchDealRegions = (
  kind: DealKind,
  level: DealRegions["level"],
  signal?: AbortSignal,
): Promise<DealRegions> => readMap(`deals/regions?kind=${kind}&level=${level}`, signal);

/** The deals on the parcels of the square `x/y` of the map at zoom 14: of every kind and year, for the screen to filter. */
export const fetchDealCell = (square: string, signal?: AbortSignal): Promise<DealCell> =>
  readMap(`deals/cells/14/${square}`, signal);

/** A factory the map cannot show, as its register writes it. */
export type Unplaced = FactoryRegister & { readonly name: string };

/** What choosing a result does: open a panel, read its place first, move the map, or say what the register does. */
export type HitTarget =
  | { panel: PanelStackEntry; at?: { lat: number; lon: number } }
  | { place: string }
  | { focus: { lat: number; lon: number } }
  | { unplaced: Unplaced }
  | null;

/** The number the parcel had, when its lot number is another now: not when only its 동's code moved. */
export const oldNumber = ({ pnu, was }: LotHit): string | null =>
  was && was.slice(10) !== pnu.slice(10) ? was : null;

/** The parcels no more under the number typed. An API deployed after this page leaves them out until then. */
export const endedLots = (found: SearchResponse): LotHit[] => found.ended_lots ?? [];

export function lotTarget(hit: LotHit): HitTarget {
  return PNU_PATTERN.test(hit.pnu)
    ? { panel: { kind: "parcel", id: hit.pnu, view: "summary" } }
    : null;
}

/** A complex opens its panel, and the map goes to it; a name on a place opens that place's parcel; any other name moves the map to it, or, a factory without a place, says what its register does. */
export function nameTarget(hit: NameHit): HitTarget {
  const at = hit.lat != null && hit.lon != null ? { lat: hit.lat, lon: hit.lon } : null;
  if (hit.complex_id && LAKEHOUSE_COMPLEX_ID_PATTERN.test(hit.complex_id)) {
    const panel = { kind: "complex", id: hit.complex_id, view: "summary" } as const;
    return { panel, ...(at && { at }) };
  }
  if (hit.place_id) return { place: hit.place_id };
  if (at) return { focus: at };
  return hit.register ? { unplaced: { ...hit.register, name: hit.name } } : null;
}

/** The parcel panel of a place, or null when it has no current parcel code. */
export function placeTarget(place: Place): HitTarget {
  const pnu = place.current_code;
  return pnu && PNU_PATTERN.test(pnu)
    ? { panel: { kind: "parcel", id: pnu, view: "summary" } }
    : null;
}
