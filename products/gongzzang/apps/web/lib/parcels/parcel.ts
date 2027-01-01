import { queryOptions } from "@tanstack/react-query";
import type { components } from "@/lib/api/foundation-data.generated";
import { ReadError } from "@/lib/http/public-read";
import { readData } from "@/lib/search/data-api";

// A parcel and what every official source says of it: one answer of the data API, whose shapes and words are its own
// (`pnpm api:generate`). Nothing is checked here again: a value the page does not know yet takes its own line away, not
// the rest (`tests/unit/parcels/unknown-values.test.tsx`).

type Schemas = components["schemas"];
type Said<Of extends { value?: unknown }> = NonNullable<Of["value"]>;

export type Parcel = Schemas["Parcel"];
type Sections = Required<Parcel["sections"]>;
/** One kind of thing said of a parcel, by its name in the answer. */
export type Section = keyof Sections;
export type SectionOf<Name extends Section> = Said<Sections[Name]>;

export type Buildings = SectionOf<"buildings">;
export type Building = Buildings["buildings"][number];
export type BuildingSite = SectionOf<"building_sites">[number];
export type Unit = Said<Schemas["UnitsSection"]>[number];
export type Edition = Schemas["ServedEdition"];

/** What a section says. Undefined when it says nothing; whether it is withheld or still to come is its `state`. */
export const saidOf = <Name extends Section>(
  parcel: Parcel | null | undefined,
  name: Name,
): SectionOf<Name> | undefined =>
  (parcel?.sections as Partial<Sections> | undefined)?.[name]?.value as SectionOf<Name> | undefined;

/** Whether its source has answered for `parcel`: only then does nothing said mean that there is none. */
export const isAnswered = (parcel: Parcel, name: Section): boolean => {
  const state = parcel.sections[name]?.state;
  return state === "given" || state === "none";
};

/** What a parcel is called by: its place, which its number may leave; by its number while the registry has no place of it. */
export const nameOf = (of: { readonly place_id?: string | null; readonly pnu: string }): string =>
  of.place_id ?? of.pnu;

/** A parcel nobody knows is null: an answer, not a failure. */
const orNull = (error: unknown): null => {
  if (error instanceof ReadError && error.status === 404) return null;
  throw error;
};

const pathOf = (name: string) => `parcels/${encodeURIComponent(name)}`;

/** One answer for every screen that shows the parcel: `name` is its place or any number it has or had, and it is kept for its other name too. */
export const parcelQuery = (name: string) =>
  queryOptions({
    queryKey: ["parcel", name],
    queryFn: async ({ client, signal }) => {
      const parcel = await readData<Parcel>(pathOf(name), signal).catch(orNull);
      if (!parcel) return null;
      // Under a name of its own nothing stands in its stead.
      const { instead_of: _, ...own } = parcel;
      for (const other of [parcel.place_id, parcel.pnu]) {
        if (other !== name) client.setQueryData(["parcel", other], own);
      }
      return parcel;
    },
    staleTime: 5 * 60_000,
  });

/** The units (호실) of the buildings on it, by building, floor and number from the bottom up. */
export const unitsQuery = (name: string) =>
  queryOptions({
    queryKey: ["parcel", name, "units"],
    queryFn: async ({ signal }): Promise<readonly Unit[]> => {
      const read = await readData<Schemas["UnitsSection"]>(`${pathOf(name)}/units`, signal).catch(
        orNull,
      );
      return read?.value ?? [];
    },
    staleTime: 5 * 60_000,
  });

/** The official prices of one building's units by their ids; of those no building is known for, with no `register_pk`. */
export const unitPricesQuery = (name: string, register_pk: string | null) =>
  queryOptions({
    queryKey: ["parcel", name, "unit-prices", register_pk],
    queryFn: async ({ signal }) => {
      const path = `${pathOf(name)}/unit-prices?register_pk=${encodeURIComponent(register_pk ?? "")}`;
      const read = await readData<Schemas["UnitPricesSection"]>(path, signal).catch(orNull);
      const units = (read?.value ?? []).flatMap((building) => building.units);
      return new Map(units.map((unit) => [unit.id, unit.official_price_history] as const));
    },
    staleTime: 60 * 60_000,
  });

/** Where each section comes from, and the day its source tells of. */
export const editionQuery = queryOptions({
  queryKey: ["parcel-edition"],
  queryFn: ({ signal }) => readData<Edition>("edition", signal),
  staleTime: 60 * 60_000,
});

/** The day or the month whose state a section of `parcel` tells; undefined when its source told none. */
export function asOf(
  edition: Edition | undefined,
  parcel: Pick<Parcel, "as_of_region" | "sections">,
  name: Section,
): string | undefined {
  const from = edition?.sections[name];
  const section = parcel.sections[name];
  // Only a section that may come from another source than its own says which.
  const other = section && "source" in section ? section.source : undefined;
  const sources = other ? from?.other_sources?.filter((one) => one.name === other) : from?.sources;
  return sources?.map((one) => one.as_of[parcel.as_of_region]).find(Boolean);
}

/** What a name was answered with, as a parcel to show: one that ended with none after it is none. */
export const standing = (parcel: Parcel | null): Parcel | null =>
  parcel?.status === "ended" ? null : parcel;
