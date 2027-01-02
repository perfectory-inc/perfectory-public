import { type Read, useRead, useReads } from "@perfectory/ui/read";
import { queryOptions, useQueryClient } from "@tanstack/react-query";
import { type RefObject, useEffect, useRef } from "react";
import { complexQuery } from "@/lib/api/complexes";
import { dongQuery } from "@/lib/api/parcels";
import { PARCEL_ZOOM as DEALS_ZOOM } from "@/lib/map/deal-prices";
import { markOpened } from "@/lib/map/foundation-vector-fill-layers";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";
import type { PanelStackEntry } from "@/lib/panel/types";
import { parcelPlaceQuery } from "@/lib/parcels/place";
import { complexPointKey, fetchSearch, type Place, standingAt } from "@/lib/search/data-api";
import { FOCUS_ZOOM, useMapStore } from "@/stores/map";

/** Where to go, once known. What could not be read moves nothing: the panel over the map reads it too and says so. */
const known = <T>(read: Read<T> | undefined): T | undefined =>
  read?.match<T | undefined>({
    waiting: () => undefined,
    lost: () => undefined,
    read: (value) => value,
  });

/** Close enough to see a parcel's shape: a 1,000㎡ one is some 70 pixels wide. */
const PARCEL_ZOOM = 18;

/**
 * Marks the parcels that are open and brings the map to the last of them, however it was opened: found, linked or from
 * another panel. One pressed on the map is where the visitor looks already: its number written in the returned ref, it is
 * only marked, by whatever name it opens, and `usePressInSight` keeps it in sight.
 */
export function useOpenedParcel(
  names: readonly string[],
  mapbox: MapboxGLLike | null,
  bring: (at: { lat: number; lon: number }, zoom: number) => void,
): RefObject<string | null> {
  const client = useQueryClient();
  const pressed = useRef<string | null>(null);
  const places = useReads((mapbox ? names : []).map(parcelPlaceQuery)).map(known);
  // The tiles may still carry a number the parcel had before.
  const codes = [
    ...names,
    ...places.flatMap((place) => (place?.history ?? []).map(({ code }) => code)),
  ]
    .filter((code) => typeof code === "string")
    .join();
  useEffect(() => {
    if (mapbox) markOpened(mapbox, "parcels", codes ? codes.split(",") : []);
  }, [mapbox, codes]);
  const name = names.at(-1);
  const { place_id, lat, lon } = places.at(-1) ?? {};
  useEffect(() => {
    // The panel reads the place too, and of a link it has it before there is a map to move.
    if (!mapbox) return;
    const on = pressed.current;
    // Until its place is known, it may be the one pressed under the number it has today.
    if (name && (name === on || !place_id)) return;
    const seen = on && client.getQueryData<Place | null>(parcelPlaceQuery(on).queryKey);
    if (place_id && seen && (standingAt(seen) ?? seen.place_id) === place_id) return;
    pressed.current = null;
    if (lat != null && lon != null) bring({ lat, lon }, PARCEL_ZOOM);
  }, [mapbox, client, name, place_id, lat, lon, bring]);
  return pressed;
}

/**
 * Where a complex stands. The search answers by name even those the complexes' own index leaves out: one with no
 * boundary stands only roughly, so its point is where the map goes and nothing is drawn or measured from it.
 */
const complexPointQuery = (id: string) =>
  queryOptions({
    queryKey: complexPointKey(id),
    queryFn: async ({ client, signal }) => {
      const complex = await client.fetchQuery(complexQuery(id));
      const found = complex && (await fetchSearch(complex.name, signal));
      const hits = (found?.groups ?? []).flatMap(({ hits }) => hits);
      const { lat, lon } = hits.find((hit) => hit.complex_id === id) ?? {};
      return { lat, lon };
    },
    staleTime: 60 * 60_000,
  });

/**
 * Brings the map to the complex or the 읍면동 whose panel is open, as `useOpenedParcel` does to a parcel. One pressed, on
 * the map or among what it shows, is where the visitor looks already; one opened over a parcel or a listing stands around it.
 */
export function useOpenedRegion(
  first: PanelStackEntry | undefined,
  mapbox: MapboxGLLike | null,
  bring: (at: { lat: number; lon: number }, zoom: number) => void,
): void {
  const { kind, id = "" } = first ?? {};
  const complex = known(useRead(kind === "complex" ? complexPointQuery(id) : null));
  const town = known(useRead(kind === "town" ? dongQuery(id.padEnd(10, "0")) : null));
  const { lat, lon } = complex ?? town ?? {};
  const pressed = useRef(false);
  useEffect(() => {
    pressed.current = useMapStore.getState().pressed?.id === id;
  }, [id]);
  useEffect(() => {
    if (!mapbox || !id || pressed.current || lat == null || lon == null) return;
    bring({ lat, lon }, kind === "complex" ? FOCUS_ZOOM : DEALS_ZOOM - 1);
  }, [mapbox, kind, id, lat, lon, bring]);
}

/** Moves the map once when `opened`, the panel a press on it opened, stands over where it was pressed. */
export function usePressInSight(
  opened: string | undefined,
  bring: (at: { lat: number; lon: number }) => void,
): void {
  useEffect(() => {
    const { pressed } = useMapStore.getState();
    useMapStore.setState({ pressed: null });
    if (pressed?.at && pressed.id === opened) bring(pressed.at);
  }, [opened, bring]);
}
