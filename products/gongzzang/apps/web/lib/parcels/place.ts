"use client";

import { Read, useRead } from "@perfectory/ui/read";
import { type QueryClient, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { fetchPlace, type Place, standingAt } from "@/lib/search/data-api";

const placeKey = (name: string) => ["panel", "parcel", "place", name] as const;
const numberKey = (place_id: string) => ["panel", "parcel", "number", place_id] as const;

/** The place a parcel is called by, its own id or a number it has or had, kept for its other names too. Null when there is none. */
export const parcelPlaceQuery = (name: string) => ({
  queryKey: placeKey(name),
  queryFn: async ({ client, signal }: { client: QueryClient; signal: AbortSignal }) => {
    const place = await fetchPlace(name, signal);
    for (const other of [place?.place_id, place?.current_code]) {
      if (other && other !== name) client.setQueryData(placeKey(other), place);
    }
    return place;
  },
  staleTime: 60 * 60_000,
});

/** The place, for what is asked by its id: the one answer every question of the parcel shares. */
export async function placeOf(client: QueryClient, name: string): Promise<Place> {
  const place = await client.fetchQuery(parcelPlaceQuery(name));
  if (!place) throw new Error("no place is called so");
  return place;
}

/** Says a number of the parcel about to be opened by its place, so that its documents do not wait for the place. */
export function tellNumber(client: QueryClient, place_id: string, pnu: string): void {
  client.setQueryData(numberKey(place_id), pnu);
}

/** What a panel of a parcel opens with: its number, with what follows it of a building or a sale, and its place. */
export interface OfParcel {
  readonly id: string;
  /** Undefined until it is known, and when it could not be read: the door says that. Null when there is none. */
  readonly place: Place | null | undefined;
}

/** A document asked for by the number, which only a parcel that is there can be without: until its place is known, it is waited for. */
export const foundAt = <T>(read: Read<T>, place: OfParcel["place"]): Read<T> =>
  read.flatMap((value) => (value == null && place === undefined ? Read.waiting : Read.of(value)));

/**
 * The parcel an address names. Its documents are asked for by a number, one in hand as it is, while its place is read
 * beside them. One that ended is not shown: the one on its spot today takes its name in the address.
 */
export function useParcel(name: string) {
  const client = useQueryClient();
  const { rename } = usePanelStack();
  const [told] = useState(() =>
    PNU_PATTERN.test(name) ? name : client.getQueryData<string>(numberKey(name)),
  );
  const place = useRead(parcelPlaceQuery(name));
  const unknown = () => undefined;
  const found = place.match({ waiting: unknown, lost: unknown, read: (there) => there });
  const today = found ? standingAt(found) : undefined;
  useEffect(() => {
    if (today) rename(name, today);
  }, [name, today, rename]);
  if (today) return { pnu: undefined, place: Read.waiting };
  const code = found?.current_code;
  return { pnu: told ?? (code && PNU_PATTERN.test(code) ? code : undefined), place };
}
