import { useQueries, useQueryClient } from "@tanstack/react-query";
import { type RefObject, useEffect, useRef } from "react";
import { markOpened } from "@/lib/map/foundation-vector-fill-layers";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";
import { parcelPlaceQuery } from "@/lib/parcels/place";
import { type Place, standingAt } from "@/lib/search/data-api";
import { useMapStore } from "@/stores/map";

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
  const places = useQueries({
    queries: names.map((name) => ({ ...parcelPlaceQuery(name), enabled: mapbox !== null })),
  });
  // The tiles may still carry a number the parcel had before.
  const codes = [
    ...names,
    ...places.flatMap(({ data }) => (data?.history ?? []).map(({ code }) => code)),
  ]
    .filter((code) => typeof code === "string")
    .join();
  useEffect(() => {
    if (mapbox) markOpened(mapbox, "parcels", codes ? codes.split(",") : []);
  }, [mapbox, codes]);
  const name = names.at(-1);
  const { place_id, lat, lon } = places.at(-1)?.data ?? {};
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

/** Moves the map once when `opened`, the panel a press on it opened, stands over where it was pressed. */
export function usePressInSight(
  opened: string | undefined,
  bring: (at: { lat: number; lon: number }) => void,
): void {
  useEffect(() => {
    const { pressed } = useMapStore.getState();
    useMapStore.setState({ pressed: null });
    if (pressed && pressed.id === opened) bring(pressed.at);
  }, [opened, bring]);
}
