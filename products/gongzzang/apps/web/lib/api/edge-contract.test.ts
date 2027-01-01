// @vitest-environment node
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  displayWidths,
  mediaFileSrc,
  PHOTO_DISPLAY,
  photoSrcSet,
  SIZED_ROOT,
  storedPhoto,
} from "@perfectory/ui/photo-src";
import { describe, expect, it } from "vitest";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import { env } from "@/lib/public-env";
import { COMPLEX_INDEX_PATH, COMPLEX_KEY_ROOT, COMPLEX_REQUEST_PREFIX } from "./complexes";

// The web's copies of what the foundation publishes are checked against their sources.
const FOUNDATION = resolve(__dirname, "../../../../../../platforms/foundation-platform");
const connections = JSON.parse(
  readFileSync(resolve(FOUNDATION, "config/r2-connections.contract.json"), "utf8"),
);

/**
 * The address prefixes a photo's sizes are served at: the zone's WAF rule lets the shared store's through
 * (infra/cdn/photos.tf), and the parcel gateway makes a listing photo's.
 */
function allowedPhotoPrefixes(display: {
  widths: number[];
  fit: string;
  metadata: string;
  formats: { format: string; max_width?: number }[];
}): string[] {
  const marked = connections.parcel_media.marked as { folder: string; sized_prefix: string };
  return [
    ["cdn-cgi/image/", "display"],
    [marked.sized_prefix, marked.folder],
  ].flatMap(([root, folder]) =>
    display.formats.flatMap((entry) =>
      display.widths
        .filter((width) => width <= (entry.max_width ?? width))
        .map(
          (width) =>
            `/${root}width=${width},fit=${display.fit},format=${entry.format},metadata=${display.metadata}/media/${folder}/sha256/`,
        ),
    ),
  );
}

describe("the web reads what the foundation publishes", () => {
  it("checks a PNU with the foundation's one pattern", () => {
    const contract = JSON.parse(
      readFileSync(resolve(FOUNDATION, "contracts/lakehouse/pnu.contract.json"), "utf8"),
    );
    expect(PNU_PATTERN.source).toBe(`^${contract.pattern}$`);
  });

  it("reads the industrial-complex documents where the contract puts them, on the profile edge", () => {
    const documents = connections.industrial_complex_documents;
    expect(COMPLEX_INDEX_PATH).toBe(documents.index_object);
    expect(documents.gateway).toBe("profile_gateway");
    expect(COMPLEX_KEY_ROOT).toBe(documents.key_root);
    expect(COMPLEX_REQUEST_PREFIX).toBe(documents.request_prefix);
    expect(new URL(env.NEXT_PUBLIC_PROFILE_EDGE_BASE_URL).host).toBe(
      connections.profile_gateway.public_hostname,
    );
  });

  it("reads the photos on the parcels' gateway", () => {
    expect(new URL(env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL).host).toBe(
      connections.parcel_by_pnu_gateway.public_hostname,
    );
  });

  // A customer's listing photo is served at its sizes alone; no address the web builds names its file.
  it("builds a listing photo's sizes the gateway makes, and no other address of it", () => {
    const marked = connections.parcel_media.marked as { folder: string; sized_prefix: string };
    expect(`${SIZED_ROOT["listing-photo"]}/`).toBe(marked.sized_prefix);
    const store = { base: "https://catalog.example", prefix: "media" };
    const sha = "a".repeat(64);
    const allowed = allowedPhotoPrefixes(connections.parcel_media.display);
    // Its pass, where it has one, stands between the size and the photo.
    for (const pass of [undefined, `4102444800.${"b".repeat(64)}`]) {
      const photo = storedPhoto(`media/${marked.folder}/sha256/${sha}.jpg`, pass);
      if (photo === null) throw new Error("a listing photo's key is a stored photo");
      const sizes = (photoSrcSet(store, photo, "webp") ?? "").split(", ");
      for (const item of [...sizes, mediaFileSrc(store, photo)]) {
        const path = new URL(item.split(" ")[0] ?? "").pathname.replace(
          `/${pass}/media/`,
          "/media/",
        );
        expect(allowed.some((prefix) => path === `${prefix}${sha}.jpg`)).toBe(true);
      }
    }
  });

  // The web builds the photo sizes the contract names, and only the option prefixes the
  // zone's WAF rule lets through (infra/cdn/photos.tf derives them from the same block).
  it("builds the photo display sizes the contract names and the edge lets through", () => {
    const display = connections.parcel_media.display as {
      widths: number[];
      fit: string;
      metadata: string;
      formats: { format: string; max_width?: number }[];
      source_formats: string[];
    };
    expect([...PHOTO_DISPLAY.widths]).toEqual(display.widths);
    expect(PHOTO_DISPLAY.fit).toBe(display.fit);
    expect(PHOTO_DISPLAY.metadata).toBe(display.metadata);
    expect(PHOTO_DISPLAY.formats.map((entry) => ({ ...entry }))).toEqual(display.formats);
    expect([...PHOTO_DISPLAY.source_formats]).toEqual(display.source_formats);
    const allowed = allowedPhotoPrefixes(display);
    const store = { base: "https://catalog.example", prefix: "media" };
    const sha = "a".repeat(64);
    for (const media_format of display.source_formats) {
      for (const entry of PHOTO_DISPLAY.formats) {
        const set = photoSrcSet(store, { sha256: sha, media_format }, entry.format) ?? "";
        const urls = set.split(", ").map((item) => new URL(item.split(" ")[0] ?? "").pathname);
        expect(urls).toHaveLength(displayWidths(entry.format).length);
        for (const path of urls) {
          expect(allowed.some((prefix) => path === `${prefix}${sha}.${media_format}`)).toBe(true);
        }
      }
    }
    const served = new RegExp(`^(?:${connections.parcel_media.path_pattern})$`);
    expect(`media/display/sha256/${sha}.jpg`).toMatch(served);
  });
});
