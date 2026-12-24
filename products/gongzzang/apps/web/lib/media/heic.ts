"use client";

import { useSyncExternalStore } from "react";

const HEIC = "image/heic,image/heif,.heic,.heif";
const unchanging = () => () => {};

/**
 * What a file input takes when it takes photos: an iPhone's HEIC too, read by `withoutHeic`. Safari is not told: it
 * hands a JPEG over by itself, and told of HEIC it hands over HEIC.
 */
export function usePhotoAccept(accept: string): string {
  const apple = useSyncExternalStore(
    unchanging,
    () => navigator.vendor.startsWith("Apple"),
    () => true,
  );
  return apple ? accept : `${accept},${HEIC}`;
}

/** A HEIC photo as a JPEG, upright and without where it was taken; any other file as it is. */
export async function withoutHeic(file: File): Promise<File> {
  // The bytes say it: Windows gives a .heic file no type, and a messenger may call one .jpg.
  if (!/^ftyp(he[iv]|mif1|msf1)/.test(await file.slice(4, 12).text())) return file;
  // 3 MB, so only for whoever has one.
  const { heicTo } = await import("heic-to/csp");
  const jpeg = await heicTo({ blob: file, type: "image/jpeg", quality: 0.9 });
  return new File([jpeg], file.name.replace(/\.\w+$/, ".jpg"), { type: "image/jpeg" });
}
