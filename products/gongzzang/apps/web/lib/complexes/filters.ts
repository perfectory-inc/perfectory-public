// apps/web/lib/complexes/filters.ts
//
// The industrial-complex screen's state lives in the URL, not in a store.
//
// `lib/listings/filters.ts` is the shape this follows — same parse/serialize pair, same
// "a default is absent from the query string" rule. The difference is that this screen actually
// navigates on every change, because a complex is opened as a panel (`?p=…`) on top of the list and
// the browser Back button has to land the reader back on the page and filter they came from.
//
// Parameter names match the API (`q`, `sido_code`, `development_stage`, `sort`, `page`) so a URL a reader
// copies out of the address bar is readable against the route it feeds.

import { DEVELOPMENT_STAGES, type DevelopmentStage } from "./wire-values";

export type ComplexSortKey = "name_asc" | "area_desc" | "official_complex_code_asc";

/** Orders this screen offers. The set the Catalog `listComplexes` route serves. */
export const COMPLEX_SORTS: readonly ComplexSortKey[] = [
  "name_asc",
  "area_desc",
  "official_complex_code_asc",
];

export const DEFAULT_COMPLEX_SORT: ComplexSortKey = "name_asc";

/**
 * Whether a value has the shape of a 시도 code (two ASCII digits). Which codes exist is the API's
 * `sido_facet`, read from the 법정동 code table — this screen keeps no list of them.
 */
export function isSidoCode(value: string): boolean {
  return /^[0-9]{2}$/.test(value);
}

export interface ComplexFilters {
  /** Name or official-code substring. Empty string means "no search word". */
  q: string;
  /** Province filter, or `undefined` for every province. */
  sidoCode: string | undefined;
  /** Development stage filter. Empty means every value. */
  stages: DevelopmentStage[];
  /** Row order. */
  sort: ComplexSortKey;
  /** Zero-indexed page. */
  page: number;
}

export const DEFAULT_COMPLEX_FILTERS: ComplexFilters = {
  q: "",
  sidoCode: undefined,
  stages: [],
  sort: DEFAULT_COMPLEX_SORT,
  page: 0,
};

function parseStages(raw: string | null): DevelopmentStage[] {
  if (!raw) return [];
  return raw
    .split(",")
    .map((value) => value.trim())
    .filter((value): value is DevelopmentStage =>
      (DEVELOPMENT_STAGES as readonly string[]).includes(value),
    );
}

function parsePage(raw: string | null): number {
  if (raw === null || raw === "") return 0;
  const parsed = Number(raw);
  // A hand-edited `page=-1` or `page=abc` is page 0, not a request the API has to defend against.
  return Number.isInteger(parsed) && parsed >= 0 ? parsed : 0;
}

export function parseComplexFiltersFromSearchParams(sp: URLSearchParams): ComplexFilters {
  const sortRaw = sp.get("sort");
  const sort: ComplexSortKey = COMPLEX_SORTS.includes(sortRaw as ComplexSortKey)
    ? (sortRaw as ComplexSortKey)
    : DEFAULT_COMPLEX_SORT;
  const sidoRaw = sp.get("sido_code");

  return {
    q: sp.get("q")?.trim() ?? "",
    sidoCode: sidoRaw !== null && isSidoCode(sidoRaw) ? sidoRaw : undefined,
    stages: parseStages(sp.get("development_stage")),
    sort,
    page: parsePage(sp.get("page")),
  };
}

/**
 * Writes the filters onto a copy of the current query string, leaving every other key alone.
 *
 * `?p=` — the panel stack — is the other key that lives here, and a filter change must not close an
 * open panel by dropping it. Defaults are deleted rather than written so a pristine screen has a
 * bare `/complexes` URL.
 */
export function applyComplexFiltersToSearchParams(
  current: URLSearchParams,
  filters: ComplexFilters,
): URLSearchParams {
  const next = new URLSearchParams(current.toString());
  setOrDelete(next, "q", filters.q.trim() === "" ? undefined : filters.q.trim());
  setOrDelete(next, "sido_code", filters.sidoCode);
  setOrDelete(
    next,
    "development_stage",
    filters.stages.length > 0 ? filters.stages.join(",") : undefined,
  );
  setOrDelete(next, "sort", filters.sort === DEFAULT_COMPLEX_SORT ? undefined : filters.sort);
  setOrDelete(next, "page", filters.page === 0 ? undefined : String(filters.page));
  return next;
}

function setOrDelete(sp: URLSearchParams, key: string, value: string | undefined): void {
  if (value === undefined) sp.delete(key);
  else sp.set(key, value);
}

/**
 * Whether a filter change should return the reader to the first page.
 *
 * Anything that changes which rows match does: staying on page 40 of a collection that just became
 * three rows long shows an empty screen and reads as "no results".
 */
export function narrowingChanged(before: ComplexFilters, after: ComplexFilters): boolean {
  return (
    before.q !== after.q ||
    before.sidoCode !== after.sidoCode ||
    before.sort !== after.sort ||
    before.stages.join(",") !== after.stages.join(",")
  );
}
