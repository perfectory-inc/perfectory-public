import { queryOptions } from "@tanstack/react-query";
import type { components } from "@/lib/api/foundation-data.generated";
import { findData, readData } from "@/lib/search/data-api";

// The industrial complexes as the data API tells them, whose shapes and words are its own (`pnpm api:generate`). Nothing
// is checked here again: a word the page has not met is shown as its source wrote it.

type Schemas = components["schemas"];

/** A complex, or a part of one, as the list of them has it. */
export type ComplexLine = Schemas["ComplexLine"];
/** All that is known of one. */
export type Complex = Schemas["Complex"];
/** What its notices say. */
export type ComplexFacts = Schemas["ComplexFacts"];

// A designation changes on the order of years.
const staleTime = 5 * 60_000;

/** Every complex of the country under one key: the list, the names on the listings and the map read this one answer. */
export const complexesQuery = queryOptions({
  queryKey: ["complexes"],
  queryFn: async ({ signal }) =>
    (await readData<Schemas["ComplexList"]>("complexes", signal)).complexes,
  staleTime,
});

/** One complex, for every screen that shows it. One nobody knows is null. */
export const complexQuery = (id: string) =>
  queryOptions({
    queryKey: ["complexes", id],
    queryFn: ({ signal }) => findData<Complex>(`complexes/${encodeURIComponent(id)}`, signal),
    staleTime,
  });

/** Its area in whole square metres, or null when its source stated none. */
export function areaOf({
  official_area_sqm: said,
}: Pick<ComplexLine, "official_area_sqm">): number | null {
  const area = said?.trim() ? Number(said) : Number.NaN;
  return Number.isFinite(area) ? Math.round(area) : null;
}
