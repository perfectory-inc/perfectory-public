import type { z } from "zod";
import { PnuSchema } from "./building-edge";
import { parcelLaneDocument } from "./edge-document";
import { ParcelNearbyByPnuSchema as Generated } from "./nearby.generated";

// What is near a parcel is its own by-PNU document on the parcel edge (`parcel-nearby` lane): the
// nearest 공항·철도역·도시철도역·초중등학교·대학 with the distance from the parcel's centroid, the 상가 count around
// it and the 고속도로 출입시설 of its 시군구, computed in Gold. The document's shape is the schema
// registry's.
export const NearbyDocumentSchema = Generated.extend({ pnu: PnuSchema });

export type Nearby = z.infer<typeof NearbyDocumentSchema>["nearby"];

/** The nearest-point entries, in the order the panel lists them. */
export const NEAREST = [
  "airport",
  "railway_station",
  "subway_station",
  "school",
  "university",
] as const;

/** A distance in the panel's words: metres below 1 km, else km to one decimal. */
export function distanceLabel(metres: number): string {
  return metres < 1000 ? `${metres}m` : `${(metres / 1000).toFixed(1)}km`;
}

/** A parcel the lane has no document for (not published yet): null, not a failure. */
export async function fetchNearby(pnu: string, signal?: AbortSignal): Promise<Nearby | null> {
  const document = await parcelLaneDocument("nearby", NearbyDocumentSchema, pnu, signal);
  if (document === null) return null;
  return document.nearby;
}
