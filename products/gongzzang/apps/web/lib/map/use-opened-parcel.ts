import { useQueries } from "@tanstack/react-query";
import { type RefObject, useEffect, useRef } from "react";
import { parcelPlaceQuery } from "@/features/parcel";
import { markOpenedParcel } from "@/lib/map/foundation-vector-fill-layers";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";

/** Close enough to see a parcel's shape: a 1,000㎡ one is some 70 pixels wide. */
const PARCEL_ZOOM = 18;

/**
 * Marks the parcels that are open and brings the map to the last of them, however it was opened: found, linked or from
 * another panel. One pressed on the map is where the visitor looks already: written in the returned ref, it is only marked.
 */
export function useOpenedParcel(
  pnus: readonly string[],
  mapbox: MapboxGLLike | null,
  bring: (at: { lat: number; lon: number }, zoom: number) => void,
): RefObject<string | null> {
  const pressed = useRef<string | null>(null);
  const places = useQueries({
    queries: pnus.map((pnu) => ({ ...parcelPlaceQuery(pnu), enabled: mapbox !== null })),
  });
  // The tiles may still carry a number the parcel had before.
  const codes = [
    ...pnus,
    ...places.flatMap(({ data }) => (data?.history ?? []).map(({ code }) => code)),
  ]
    .filter((code) => typeof code === "string")
    .join();
  useEffect(() => {
    if (mapbox) markOpenedParcel(mapbox, codes ? codes.split(",") : []);
  }, [mapbox, codes]);
  const pnu = pnus.at(-1);
  const { lat, lon } = places.at(-1)?.data ?? {};
  useEffect(() => {
    if (lat == null || lon == null || pressed.current === pnu) return;
    bring({ lat, lon }, PARCEL_ZOOM);
  }, [pnu, lat, lon, bring]);
  useEffect(
    () => () => {
      if (pressed.current === pnu) pressed.current = null;
    },
    [pnu],
  );
  return pressed;
}
