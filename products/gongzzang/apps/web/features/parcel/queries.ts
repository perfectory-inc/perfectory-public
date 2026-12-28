// The parcel views' reads, keyed as `PanelEntryView` keys a view (`["panel", kind, view, id]`), so
// the panel's own sections and the pushed views share one cache entry per read.

import type { QueryClient } from "@tanstack/react-query";
import { fetchBuildings } from "@/lib/api/buildings";
import { placeOf } from "@/lib/parcels/place";
import { fetchBuildingSites } from "@/lib/search/data-api";
import { fetchRegisterMasters } from "./facts/register-masters/register-masters";

export const parcelBuildingsQuery = (pnu: string) => ({
  queryKey: ["panel", "parcel", "buildings", pnu] as const,
  queryFn: ({ signal }: { signal: AbortSignal }) => fetchBuildings(pnu, signal),
  staleTime: 5 * 60_000,
});

export const parcelRegisterMastersQuery = (pnu: string) => ({
  queryKey: ["panel", "parcel", "register-masters", pnu] as const,
  queryFn: ({ signal }: { signal: AbortSignal }) => fetchRegisterMasters(pnu, signal),
  // The 총괄표제부 is a monthly hub.go.kr release.
  staleTime: 60 * 60_000,
});

export const parcelBuildingSitesQuery = (pnu: string) => ({
  queryKey: ["panel", "parcel", "building-sites", pnu] as const,
  queryFn: async ({ client, signal }: { client: QueryClient; signal: AbortSignal }) =>
    fetchBuildingSites((await placeOf(client, pnu)).place_id, signal),
  staleTime: 60 * 60_000,
});
