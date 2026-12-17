// The one way the web names a stored photo and its display sizes (root ADR-0634): every photo the
// screens show — 공매, 경매 and 매물 — is stored once under its content hash in a media store
// (`<prefix>/display/sha256/<hex>.<ext>`, root ADR-0298, ADR-0626 §6-1). Its display sizes are made at
// the edge when it is viewed: Cloudflare's image transformation of the stored file, at a width and in a
// format of the contract's list (`config/r2-connections.contract.json` `parcel_media.display`), and the
// zone's WAF rule lets only those through (`infra/cdn/photos.tf`). A store is where it is served from
// and its key prefix; the screens differ only in which store they read. Moving to another resizer
// (imgproxy, ADR-0634) changes this file and the edge, nothing else.

/**
 * Where a media store is served from: a public base URL and the key prefix inside it, or — for a
 * private store whose objects are reached through an authorized route (매물 사진) — the URL of the
 * stored file. The edge makes display sizes of a public store's photos only.
 */
export type MediaStore =
  | { readonly base: string; readonly prefix: string }
  | { readonly file: (file: StoredFile) => string };

/** A stored file: its content hash and the extension it was stored under. */
export type StoredFile = { readonly sha256: string; readonly media_format: string };

/**
 * The display sizes the edge makes (root ADR-0634): each width (longest side; `scale-down` never makes
 * one larger than the stored file) in each format up to the format's own limit, of a stored file whose
 * format the edge reads. A copy of `parcel_media.display`, held to it by edge-contract.test.ts.
 */
export const PHOTO_DISPLAY = {
  widths: [400, 960, 1920],
  fit: "scale-down",
  formats: [{ format: "avif", max_width: 1200 }, { format: "webp" }],
  source_formats: ["jpg", "png", "gif", "webp"],
} as const;

export type DisplayFormat = (typeof PHOTO_DISPLAY.formats)[number]["format"];

type PublicStore = { readonly base: string; readonly prefix: string };

function root(store: PublicStore): string {
  return `${store.base.replace(/\/$/, "")}/${store.prefix.replace(/^\/|\/$/g, "")}`;
}

/**
 * A listing photo's key (`<prefix>/display/sha256/<hex>.<ext>`, the shared media store the import writes
 * to, root ADR-0634) as the stored file it names; `null` for a key of any other shape.
 */
export function storedPhoto(key: string): StoredFile | null {
  const match = /\/display\/sha256\/([0-9a-f]{64})\.([a-z0-9]+)$/.exec(key);
  return match ? { sha256: match[1] as string, media_format: match[2] as string } : null;
}

/** The URL of a stored file itself (a photo's original, a map, a PDF). */
export function mediaFileSrc(store: MediaStore, file: StoredFile): string {
  if ("file" in store) return store.file(file);
  return `${root(store)}/display/sha256/${file.sha256}.${file.media_format}`;
}

/** The widths the edge makes in one format: the contract's, up to that format's own limit. */
export function displayWidths(format: DisplayFormat): number[] {
  const spec = PHOTO_DISPLAY.formats.find((entry) => entry.format === format);
  if (!spec) return [];
  const limit = "max_width" in spec ? spec.max_width : Number.POSITIVE_INFINITY;
  return PHOTO_DISPLAY.widths.filter((width) => width <= limit);
}

function resizable(store: MediaStore, file: StoredFile): store is PublicStore {
  return (
    !("file" in store) &&
    (PHOTO_DISPLAY.source_formats as readonly string[]).includes(file.media_format)
  );
}

function sizedSrc(
  store: PublicStore,
  file: StoredFile,
  width: number,
  format: DisplayFormat,
): string {
  const options = `width=${width},fit=${PHOTO_DISPLAY.fit},format=${format}`;
  const base = store.base.replace(/\/$/, "");
  const prefix = store.prefix.replace(/^\/|\/$/g, "");
  return `${base}/cdn-cgi/image/${options}/${prefix}/display/sha256/${file.sha256}.${file.media_format}`;
}

/**
 * A stored photo's display sizes in one format as a `srcset` (`<url> <width>w, …`), smallest first;
 * `null` when the edge makes none of this file (a private store, or a format it does not read).
 */
export function photoSrcSet(
  store: MediaStore,
  file: StoredFile,
  format: DisplayFormat,
): string | null {
  if (!resizable(store, file)) return null;
  const widths = displayWidths(format);
  if (widths.length === 0) return null;
  return widths.map((width) => `${sizedSrc(store, file, width, format)} ${width}w`).join(", ");
}

/**
 * The smallest WebP display size: the `src` (WebP is read by 97% of browsers, caniuse 2026-11; a browser
 * that reads neither falls back to the stored file on error). The stored file itself when the edge makes
 * none of it.
 */
export function photoSrc(store: MediaStore, file: StoredFile): string {
  if (!resizable(store, file)) return mediaFileSrc(store, file);
  const [smallest] = displayWidths("webp");
  return smallest === undefined
    ? mediaFileSrc(store, file)
    : sizedSrc(store, file, smallest, "webp");
}
