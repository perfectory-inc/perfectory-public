// apps/web/components/media/photo-grid.tsx
"use client";
import { useState } from "react";
import {
  type MediaStore,
  mediaFileSrc,
  photoSrc,
  photoSrcSet,
  type StoredFile,
} from "@/lib/media/photo-src";

/** One photo of a grid: the stored file its display sizes are made from, and its caption if any. */
export type GridPhoto = StoredFile & { readonly title?: string | null };

/** A tile is a third of the panel: 160px wide on a desktop panel, a third of a phone. */
const TILE_SIZES = "(max-width: 640px) 33vw, 160px";

/**
 * Stored photos as a three-column grid in the given order (the source's own, root ADR-0070), each
 * at a display size the edge makes from it (root ADR-0634). Every screen that shows photos — 공매, 경매, 매물 — shows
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
          className="relative aspect-[4/3] w-full overflow-hidden rounded-md bg-[var(--color-surface-cream-strong)]"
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

/**
 * One photo at a display size the edge makes from it (root ADR-0634): AVIF, else WebP, the browser taking
 * the smallest width that fills the tile at its pixel density, loaded lazily. The tile links to the
 * stored file itself, so the original is fetched only when asked for. The stored file itself is shown
 * when the edge makes no size of it (a private store, a format it does not read) or a size fails.
 */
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
  const [resized, setResized] = useState(true);
  const file = mediaFileSrc(store, photo);
  const webp = photoSrcSet(store, photo, "webp");
  const avif = photoSrcSet(store, photo, "avif");
  return (
    <a
      href={file}
      target="_blank"
      rel="noopener noreferrer"
      title={viewOriginal}
      className="block h-full w-full"
    >
      {resized && webp ? (
        <picture>
          {avif ? <source type="image/avif" srcSet={avif} sizes={sizes} /> : null}
          <img
            src={photoSrc(store, photo)}
            srcSet={webp}
            sizes={sizes}
            alt={alt}
            loading="lazy"
            decoding="async"
            onError={() => setResized(false)}
            className="h-full w-full object-cover"
          />
        </picture>
      ) : (
        // biome-ignore lint/performance/noImgElement: immutable content-addressed CDN media (sha256); the Next optimizer adds a hop for no gain.
        <img
          src={file}
          alt={alt}
          loading="lazy"
          decoding="async"
          className="h-full w-full object-cover"
        />
      )}
    </a>
  );
}
