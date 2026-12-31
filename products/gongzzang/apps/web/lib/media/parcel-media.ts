import { type MediaStore, mediaFileSrc, type StoredFile } from "@perfectory/ui/photo-src";
import { env } from "@/lib/public-env";

/**
 * The catalog edge serves each onbid media object content-addressed by its sha256,
 * off the same host the by-PNU documents come from; a photo's display sizes are made from it at the
 * edge when it is viewed. 경매 photos are stored in the same store.
 */
export function parcelMediaStore(): MediaStore {
  return { base: env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL, prefix: "media" };
}

/** The public URL of a photo, map, appraisal report or announcement attachment. */
export function onbidMediaSrc(photo: StoredFile): string {
  return mediaFileSrc(parcelMediaStore(), photo);
}
