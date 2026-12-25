import { useQuery } from "@tanstack/react-query";
import { type RefObject, useEffect, useRef } from "react";
import { parcelPlaceQuery } from "@/features/parcel";
import { markOpenedParcel } from "@/lib/map/foundation-vector-fill-layers";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";

/** Close enough to see a parcel's shape: a 1,000㎡ one is some 70 pixels wide. */
const PARCEL_ZOOM = 18;

/**
 * Marks the parcel whose panel is open and brings the map to it, however it was opened: found, linked or from another
 * panel. One pressed on the map is where the visitor looks already: written in the returned ref, it is only marked.
 */
export function useOpenedParcel(
  pnu: string | undefined,
  mapbox: MapboxGLLike | null,
  bring: (at: { lat: number; lon: number }, zoom: number) => void,
): RefObject<string | null> {
  const pressed = useRef<string | null>(null);
  const place = useQuery({
    ...parcelPlaceQuery(pnu ?? ""),
    enabled: pnu !== undefined && mapbox !== null,
  }).data;
  useEffect(() => {
    if (!mapbox) return;
    // The tiles may still carry a number the parcel had before.
    const codes = [pnu, ...(place?.history ?? []).map(({ code }) => code)];
    markOpenedParcel(
      mapbox,
      codes.filter((code) => typeof code === "string"),
    );
  }, [mapbox, pnu, place]);
  const { lat, lon } = place ?? {};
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
