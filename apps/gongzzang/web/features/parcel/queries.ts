// The parcel views' reads, keyed as `PanelEntryView` keys a view (`["panel", kind, view, id]`), so
// the panel's own sections and the pushed views share one cache entry per read.

import { fetchBuildings } from "@/lib/api/buildings";
import { fetchBuildingSites, fetchParcelPlace } from "@/lib/search/data-api";

export const parcelBuildingsQuery = (pnu: string) => ({
  queryKey: ["panel", "parcel", "buildings", pnu] as const,
  queryFn: ({ signal }: { signal: AbortSignal }) => fetchBuildings(pnu, signal),
  staleTime: 5 * 60_000,
});

export const parcelPlaceQuery = (pnu: string) => ({
  queryKey: ["panel", "parcel", "place", pnu] as const,
  queryFn: ({ signal }: { signal: AbortSignal }) => fetchParcelPlace(pnu, signal),
  staleTime: 60 * 60_000,
});

export const parcelBuildingSitesQuery = (pnu: string) => ({
  queryKey: ["panel", "parcel", "building-sites", pnu] as const,
  queryFn: ({ signal }: { signal: AbortSignal }) => fetchBuildingSites(pnu, signal),
  staleTime: 60 * 60_000,
});
