// The one way the web names a stored photo and its display sizes: every photo the screens show — 공매, 경매
// and 매물 — is stored once under its content hash in a media store
// (`<prefix>/<folder>/sha256/<hex>.<ext>`: display, document for a paper (PDF) checked to be shown, or listing-photo for
// a customer's listing photo, which the edge serves only while a published listing names it, and at its display sizes
// alone). Its display sizes are made at the edge when it is viewed:
// Cloudflare's image transformation of the stored file, at a width and in a format of the contract's
// list (`config/r2-connections.contract.json` `parcel_media.display`), and the zone's WAF rule lets
// only those through (`infra/cdn/photos.tf`); a listing photo's sizes are the parcel gateway's, named by the same
// options (`parcel_media.marked`). A store is where it is served from and its key prefix;
// the screens differ only in which store they read. Moving to another resizer (imgproxy) changes this
// file and the edge, nothing else.

/**
 * Where a media store is served from: a public base URL and the key prefix inside it, or — for a
 * private store whose objects are reached through an authorized route (매물 사진) — the URL of the
 * stored file. The edge makes display sizes of a public store's photos only.
 */
export type MediaStore =
  | { readonly base: string; readonly prefix: string }
  | { readonly file: (file: StoredFile) => string };

/**
 * A stored file: its content hash, the extension it was stored under, and its folder (when unnamed, `document` for a PDF
 * and `display` for the rest).
 */
export type StoredFile = {
  readonly sha256: string;
  readonly media_format: string;
  readonly folder?: "display" | "listing-photo";
};

/** One photo of a set: the stored file its display sizes are made from, and its caption if any. */
export type GridPhoto = StoredFile & { readonly title?: string | null };

/**
 * The display sizes the edge makes: each width (longest side; `scale-down` never makes
 * one larger than the stored file) in each format up to the format's own limit, of a stored file whose
 * format the edge reads. A copy of `parcel_media.display`, held to it by edge-contract.test.ts.
 */
export const PHOTO_DISPLAY = {
  widths: [400, 960, 1920],
  fit: "scale-down",
  metadata: "none",
  formats: [{ format: "avif", max_width: 1200 }, { format: "webp" }],
  source_formats: ["jpg", "png", "gif", "webp"],
} as const;

/** Where each folder's display sizes are: Cloudflare's own transformation path, or the gateway's for listing photos. */
export const SIZED_ROOT = { display: "cdn-cgi/image", "listing-photo": "media/sized" } as const;

export type DisplayFormat = (typeof PHOTO_DISPLAY.formats)[number]["format"];

type PublicStore = { readonly base: string; readonly prefix: string };

function root(store: PublicStore): string {
  return `${store.base}/${store.prefix}`;
}

/**
 * A listing photo's key (`<prefix>/listing-photo/sha256/<hex>.<ext>`, or an old one in the shared `display` folder) as
 * the stored file it names; `null` for a key of any other shape.
 */
export function storedPhoto(key: string): StoredFile | null {
  const match = /\/(display|listing-photo)\/sha256\/([0-9a-f]{64})\.([a-z0-9]+)$/.exec(key);
  return match
    ? {
        folder: match[1] as "display" | "listing-photo",
        sha256: match[2] as string,
        media_format: match[3] as string,
      }
    : null;
}

function storedPath(file: StoredFile): string {
  const folder = file.folder ?? (file.media_format === "pdf" ? "document" : "display");
  return `${folder}/sha256/${file.sha256}.${file.media_format}`;
}

/**
 * The URL a stored file opens at: the file itself (a photo's original, a map, a PDF), or its largest display size for a
 * listing photo of the public store, whose file is not served.
 */
export function mediaFileSrc(store: MediaStore, file: StoredFile): string {
  if ("file" in store) return store.file(file);
  if (file.folder === "listing-photo") {
    return sizedSrc(store, file, Math.max(...displayWidths("webp")), "webp");
  }
  return `${root(store)}/${storedPath(file)}`;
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
  const options = `width=${width},fit=${PHOTO_DISPLAY.fit},format=${format},metadata=${PHOTO_DISPLAY.metadata}`;
  return `${store.base}/${SIZED_ROOT[file.folder ?? "display"]}/${options}/${store.prefix}/${storedPath(file)}`;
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
 * that reads neither falls back to {@link mediaFileSrc} on error). The stored file itself when the edge makes
 * none of it.
 */
export function photoSrc(store: MediaStore, file: StoredFile): string {
  if (!resizable(store, file)) return mediaFileSrc(store, file);
  const [smallest] = displayWidths("webp");
  return smallest === undefined
    ? mediaFileSrc(store, file)
    : sizedSrc(store, file, smallest, "webp");
}
