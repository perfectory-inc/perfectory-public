// apps/web/components/media/photo-grid.tsx
"use client";
import { type MediaStore, mediaFileSrc, type StoredFile } from "@/lib/media/photo-src";
import { StoredImage } from "./stored-image";

/** One photo of a grid: the stored file its display sizes are made from, and its caption if any. */
export type GridPhoto = StoredFile & { readonly title?: string | null };

/** One photo as a tile that links to the stored file itself (a listing photo's largest size), fetched only when asked for. */
export function PhotoTile({
  store,
  photo,
  alt,
  viewOriginal,
  sizes,
}: {
  store: MediaStore;
  photo: StoredFile;
  alt: string;
  viewOriginal: string;
  /** The `sizes` of the slot the photo fills. */
  sizes: string;
}) {
  return (
    <a
      href={mediaFileSrc(store, photo)}
      target="_blank"
      rel="noopener noreferrer"
      title={viewOriginal}
      className="block h-full w-full"
    >
      <StoredImage
        store={store}
        photo={photo}
        alt={alt}
        sizes={sizes}
        className="h-full w-full object-cover"
      />
    </a>
  );
}
