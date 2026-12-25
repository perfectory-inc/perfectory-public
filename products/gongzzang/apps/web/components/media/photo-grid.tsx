// apps/web/components/media/photo-grid.tsx
"use client";
import { type MediaStore, mediaFileSrc, type StoredFile } from "@/lib/media/photo-src";
import { StoredImage } from "./stored-image";

/** One photo of a grid: the stored file its display sizes are made from, and its caption if any. */
export type GridPhoto = StoredFile & { readonly title?: string | null };

/** A tile is a third of the panel: 160px wide on a desktop panel, a third of a phone. */
const TILE_SIZES = "(max-width: 640px) 33vw, 160px";

/**
 * Stored photos as a three-column grid in the given order (the source's own), each
 * at a display size the edge makes from it. Every screen that shows photos — 공매, 경매, 매물 — shows
 * them here; they differ only in the store they read.
 */
export function PhotoGrid({
  store,
  photos,
  altFallback,
  viewOriginal,
}: {
  store: MediaStore;
  photos: readonly GridPhoto[];
  altFallback: string;
  viewOriginal: string;
}) {
  if (photos.length === 0) return null;
  return (
    <ul className="mt-2 grid grid-cols-3 gap-2">
      {photos.map((photo, index) => (
        <li
          // biome-ignore lint/suspicious/noArrayIndexKey: the same bytes may be shown twice; order is the identity.
          key={`${photo.sha256}-${index}`}
          className="relative aspect-[4/3] w-full overflow-hidden rounded-md bg-surface-cream-strong"
        >
          <PhotoTile
            store={store}
            photo={photo}
            alt={photo.title ?? altFallback}
            viewOriginal={viewOriginal}
          />
        </li>
      ))}
    </ul>
  );
}

/** One photo as a tile that links to the stored file itself (a listing photo's largest size), fetched only when asked for. */
export function PhotoTile({
  store,
  photo,
  alt,
  viewOriginal,
  sizes = TILE_SIZES,
}: {
  store: MediaStore;
  photo: StoredFile;
  alt: string;
  viewOriginal: string;
  /** The `sizes` of the slot the photo fills; a grid tile by default. */
  sizes?: string;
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
