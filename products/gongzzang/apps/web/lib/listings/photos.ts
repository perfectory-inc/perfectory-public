import type { MediaStore } from "@/lib/media/photo-src";
import { API } from "@/lib/routes";

type ListingPhotoRef = {
  photo_id: string;
  r2_key: string;
};

export function listingPhotoImageSrc(listingId: string, photo: ListingPhotoRef): string {
  return API.proxy.listingPhoto(listingId, photo.photo_id);
}

/**
 * A listing photo is private (a draft listing's photos are its owner's), so its stored file is reached
 * through the photo's own authorized route, which redirects to a short-lived signed URL. The edge makes
 * display sizes of public stores only (root ADR-0634 §6), so a listing photo is shown as stored.
 */
export function listingPhotoStore(listingId: string, photo: ListingPhotoRef): MediaStore {
  const route = listingPhotoImageSrc(listingId, photo);
  return { file: () => route };
}
