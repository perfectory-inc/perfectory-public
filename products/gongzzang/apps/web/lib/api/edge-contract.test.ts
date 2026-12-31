// @vitest-environment node
import { readdirSync, readFileSync } from "node:fs";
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
import * as z from "zod/mini";
import { DocumentSchema as UnitPriceDocumentSchema } from "@/features/parcel/facts/buildings/unit-price";
import { DocumentSchema as CourtAuctionDocumentSchema } from "@/features/parcel/facts/court-auction/court-auction";
import { DocumentSchema as PublicAuctionDocumentSchema } from "@/features/parcel/facts/public-auction/public-auction";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import { MAP_EDIT_OVERLAY_UNITS, mapEditOverlayUrl } from "@/lib/map/map-edit-overlay";
import { env } from "@/lib/public-env";
import { EdgeBuildingPageSchema, EdgeBuildingProfileSchema } from "./building-edge";
import { COMPLEX_INDEX_PATH, COMPLEX_KEY_ROOT, COMPLEX_REQUEST_PREFIX } from "./complexes";
import { ParcelDocumentSchema } from "./parcels";

// The web's copies of what the foundation publishes are checked against their sources: the
// schema registry for the pack lanes, the Rust constant for the building document.
const FOUNDATION = resolve(__dirname, "../../../../../../platforms/foundation-platform");
const connections = JSON.parse(
  readFileSync(resolve(FOUNDATION, "config/r2-connections.contract.json"), "utf8"),
);
const lanes = connections.by_pnu_lanes;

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
const lane = lanes["unit-price"];
const registry = JSON.parse(
  readFileSync(resolve(FOUNDATION, "contracts/schema-registry/registry.json"), "utf8"),
) as {
  subjects: {
    subject: string;
    owner: { lane: string };
    revision: { major: number; schema_version: string; aliases?: string[] };
  }[];
};
const buildingPanel = readFileSync(
  resolve(FOUNDATION, "crates/foundation-contracts/src/building_panel.rs"),
  "utf8",
);
const buildingVersion = buildingPanel.match(
  /pub const BUILDING_DOCUMENT_SCHEMA_VERSION: &str = "([^"]+)";/,
)?.[1];
const buildingPageVersion = buildingPanel.match(
  /pub const BUILDING_PAGE_SCHEMA_VERSION: &str = "([^"]+)";/,
)?.[1];

/** The records of what each published by-PNU document holds, and the schema the web reads it by. */
const RECORDS = resolve(FOUNDATION, "contracts/by-pnu-documents");
const READ_BY = {
  building_by_pnu_page: EdgeBuildingPageSchema,
  building_by_pnu_profile: EdgeBuildingProfileSchema,
  parcel_public_auction_by_pnu: PublicAuctionDocumentSchema,
  unit_price_by_pnu: UnitPriceDocumentSchema,
};
/** Any other is a section of the parcel's own document, under the same names, or one the web does not read. */
const readerOf = (file: string): z.ZodMiniType =>
  READ_BY[file.split(".")[1] as keyof typeof READ_BY] ?? ParcelDocumentSchema;

type Shape = {
  properties?: Record<string, Shape>;
  items?: Shape;
  required?: string[];
  anyOf?: Shape[];
};
const only = (shape: Shape | undefined): Shape | undefined =>
  shape?.anyOf?.find(({ properties, items }) => properties ?? items) ?? shape;

/** The object `path` names a member of; undefined where the web does not read that far. */
const holderOf = (document: Shape, path: string): Shape | undefined =>
  path
    .split(".")
    .slice(0, -1)
    .reduce<Shape | undefined>((at, step) => {
      const member = only(at?.properties?.[step.replace("[]", "")]);
      return step.endsWith("[]") ? only(member?.items) : member;
    }, document);

describe("the web reads what the foundation publishes", () => {
  // 2026-12-28: five units without an area hid the 1,024 of an apartment complex, the field being required here alone.
  it.each(readdirSync(RECORDS))("reads %s without any field it may leave out", (file) => {
    const fields: { path: string; required: boolean }[] = JSON.parse(
      readFileSync(resolve(RECORDS, file), "utf8"),
    );
    const taken = z.toJSONSchema(readerOf(file), { io: "input", unrepresentable: "any" }) as Shape;
    const refused = fields
      .filter(({ required }) => !required)
      .map(({ path }) => path)
      .filter((path) => holderOf(taken, path)?.required?.includes(path.split(".").at(-1) ?? ""));
    expect(refused).toEqual([]);
  });

  it("checks a PNU with the foundation's one pattern", () => {
    const contract = JSON.parse(
      readFileSync(resolve(FOUNDATION, "contracts/lakehouse/pnu.contract.json"), "utf8"),
    );
    expect(PNU_PATTERN.source).toBe(`^${contract.pattern}$`);
  });

  // The map polls the edit overlay of every unit staff can edit, and only those
  // (parcel geometry takes none).
  it("polls the edit overlay of exactly the units the edit store takes edits for", () => {
    expect([...MAP_EDIT_OVERLAY_UNITS].sort()).toEqual(
      Object.entries(connections.map_edit_gateway.units)
        .filter(([, unit]) => (unit as { editable?: boolean }).editable === true)
        .map(([name]) => name)
        .sort(),
    );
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

  it("reads each by-PNU edge, the edit overlay and the media on its gateway's host", () => {
    expect(new URL(env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL).host).toBe(
      connections.parcel_by_pnu_gateway.public_hostname,
    );
    expect(new URL(env.NEXT_PUBLIC_BUILDING_EDGE_BASE_URL).host).toBe(
      connections.building_by_pnu_gateway.public_hostname,
    );
    expect(new URL(env.NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL).host).toBe(
      connections.map_edit_gateway.public_hostname,
    );
    // The by-PNU readers write these prefixes, a kind inserted before by-pnu (by_pnu_lane_rule).
    expect(connections.parcel_by_pnu_gateway.request_path.prefix).toBe("/v1/parcels/by-pnu/");
    expect(connections.building_by_pnu_gateway.request_path.prefix).toBe("/v1/buildings/by-pnu/");
    expect(mapEditOverlayUrl("https://edge.example", "complex")).toBe(
      `https://edge.example${connections.map_edit_gateway.request_path.prefix}/overlay/complex`,
    );
  });

  it("accepts the building document version the publisher writes", () => {
    expect(buildingVersion).toBeDefined();
    expect(EdgeBuildingProfileSchema.shape.schema_version.options).toContain(buildingVersion);
    expect(EdgeBuildingPageSchema.shape.schema_version.options).toContain(buildingPageVersion);
  });

  it("reads the unit price lane's host from the contract", () => {
    expect(new URL(env.NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL).host).toBe(lane.public_hostname);
  });

  // 2026-10-29: a web build that refused the public auction v2 document showed no auction at all.
  // The lane's versions live in the schema registry, never on its contract line: the
  // web takes every string of every major the registry lists for the lane's subject.
  it.each([
    ["parcel-public-auction", PublicAuctionDocumentSchema],
    ["parcel-court-auction", CourtAuctionDocumentSchema],
    ["unit-price", UnitPriceDocumentSchema],
  ] as const)("accepts every %s document version the lane can serve", (name, schema) => {
    expect(lanes[name].document_schema_version).toBeUndefined();
    const entry = registry.subjects.find((subject) => subject.owner.lane === name);
    expect(entry).toBeDefined();
    const revision = entry?.revision;
    const servable = new Set<string>(
      revision === undefined
        ? []
        : [
            `${entry?.subject}.v${revision.major}`,
            revision.schema_version,
            ...(revision.aliases ?? []),
          ],
    );
    for (const version of servable) {
      expect(schema.shape.schema_version.options).toContain(version);
    }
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
