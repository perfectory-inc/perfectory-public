import { useQueries, useQueryClient } from "@tanstack/react-query";
import { type RefObject, useEffect, useRef } from "react";
import { markOpened } from "@/lib/map/foundation-vector-fill-layers";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";
import { parcelPlaceQuery } from "@/lib/parcels/place";
import { type Place, standingAt } from "@/lib/search/data-api";

/** Close enough to see a parcel's shape: a 1,000㎡ one is some 70 pixels wide. */
const PARCEL_ZOOM = 18;

/**
 * Marks the parcels that are open and brings the map to the last of them, however it was opened: found, linked or from
 * another panel. One pressed on the map is where the visitor looks already: its number written in the returned ref, it is
 * only marked, by whatever name it opens.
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
    const on = pressed.current;
    // Until its place is known, it may be the one pressed under the number it has today.
    if (name && (name === on || !place_id)) return;
    const seen = on && client.getQueryData<Place | null>(parcelPlaceQuery(on).queryKey);
    if (place_id && seen && (standingAt(seen) ?? seen.place_id) === place_id) return;
    pressed.current = null;
    if (lat != null && lon != null) bring({ lat, lon }, PARCEL_ZOOM);
  }, [client, name, place_id, lat, lon, bring]);
  return pressed;
}
