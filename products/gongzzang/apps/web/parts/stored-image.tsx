"use client";
import { useState } from "react";
import {
  type MediaStore,
  mediaFileSrc,
  photoSrc,
  photoSrcSet,
  type StoredFile,
} from "@/lib/media/photo-src";

/**
 * One stored photo at a display size the edge makes from it: AVIF, else WebP, the browser taking the smallest width
 * that fills its slot at its pixel density, loaded lazily. The stored file itself is shown when the edge makes no size
 * of it (a private store, a format it does not read) or a size fails.
 */
export function StoredImage({
  store,
  photo,
  alt,
  sizes,
  className,
}: {
  store: MediaStore;
  photo: StoredFile;
  alt: string;
  /** The `sizes` of the slot the photo fills. */
  sizes: string;
  className?: string;
}) {
  const [resized, setResized] = useState(true);
  const webp = photoSrcSet(store, photo, "webp");
  const avif = photoSrcSet(store, photo, "avif");
  const image = { alt, loading: "lazy", decoding: "async", className } as const;
  if (!resized || !webp) {
    // biome-ignore lint/performance/noImgElement: immutable content-addressed CDN media (sha256); the Next optimizer adds a hop for no gain.
    return <img {...image} alt={alt} src={mediaFileSrc(store, photo)} />;
  }
  return (
    <picture>
      {avif ? <source type="image/avif" srcSet={avif} sizes={sizes} /> : null}
      <img
        {...image}
        alt={alt}
        src={photoSrc(store, photo)}
        srcSet={webp}
        sizes={sizes}
        onError={() => setResized(false)}
      />
    </picture>
  );
}
