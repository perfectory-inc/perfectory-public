import { readFile } from "node:fs/promises";
import { gunzipSync } from "node:zlib";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import connectionContract from "../../../../config/r2-connections.contract.json";
import { canonicalRequest } from "../src/index";
import {
  PackFormatError,
  findEntry,
  forgetPacks,
  packKey,
  packReads,
  parseHead,
  resolvePacks,
  type PackPlan,
} from "../src/packs";
import { OWN, PARCEL } from "../src/lane";
import { colo } from "./fakes";
import { keyOf, placesKey, placesPack, type Written, writePack } from "./places";

// A document past what one request may copy is served as pages. Page 1 is the
// entry's own member and answers the PNU's path; page n follows it in the body, found by the pack
// header's pages table, and answers `<pnu>/<n>`. The 2026-10-28 stop it ends: one building
// document of 268,404 compressed bytes refused the whole building lane. PNUs sit in the
// repository-reserved synthetic namespace (tools/semgrep/rules/public-repository-safety.yml).
const UNIT = "9999900000";
const PAGED = "9999900000100010000";
const WHOLE = "9999900000100000000";
const LATER = "9999900000200000000";
const POLICY = connectionContract.by_pnu_section_packs;
const PAGES = POLICY.read_path.request_cpu_budget.pages;
const GATEWAY = connectionContract.building_by_pnu_gateway;
const fixtures = new URL("fixtures/section-packs/", import.meta.url);

/// A building documents pack of the dong, keyed as the publisher keys it (each PNU under its place).
function writeDocuments(entries: Written[], patch: number | null = null): Uint8Array {
  return writePack(
    entries.map((entry) => ({ ...entry, key: keyOf(entry.key) })),
    { unit: UNIT, patch },
  );
}

/// R2 as the read path uses it: a head read by `Range` header, a member by offset and length.
function bucketOf(objects: Record<string, Uint8Array>) {
  return {
    async get(key: string, options?: { range?: Headers | { offset?: number; length?: number } }) {
      const bytes = objects[key];
      if (bytes === undefined) return null;
      let slice = bytes;
      const range = options?.range;
      if (range instanceof Headers) {
        const [, from = "0", to = "0"] = (range.get("Range") ?? "").match(/^bytes=(\d+)-(\d+)$/) ?? [];
        slice = bytes.slice(Number(from), Math.min(Number(to) + 1, bytes.length));
      } else if (range !== undefined) {
        const start = range.offset ?? 0;
        const length = range.length ?? bytes.length - start;
        if (start + length > bytes.length) throw new Error(`range ${start}+${length} is past ${bytes.length}`);
        slice = bytes.slice(start, start + length);
      }
      return { etag: "0123456789abcdef", size: bytes.length, body: new Blob([slice]).stream(), arrayBuffer: async () => slice.buffer };
    },
  } as unknown as Pick<R2Bucket, "get">;
}

const ctx = { waitUntil: () => undefined, passThroughOnException: () => undefined } as unknown as ExecutionContext;

function plan(patches: number[] = [], lane = OWN): PackPlan {
  return {
    keyedBy: "place",
    sections: lane.sections.map((name) => ({ name, generation: 1, patchFloor: 0 })),
    unitLength: UNIT.length,
    fingerprint: "packs-g1",
    lane,
    dataThrough: "",
    closedRevision: 0,
    patches: patches.map((patch) => ({ patch, units: new Set([UNIT]), indexUnits: new Map() })),
  };
}

/// The parcel lane's place index of the dong's PNUs.
const places = { [placesKey(UNIT)]: placesPack([WHOLE, PAGED, LATER]) };

async function answer(objects: Record<string, Uint8Array>, pnu: string, page: number, patches: number[] = []): Promise<string | number> {
  const resolved = await resolvePacks(packReads(bucketOf({ ...places, ...objects }), ctx), plan(patches), plan([], PARCEL), pnu, page);
  return resolved.kind === "document" ? gunzipSync(resolved.member).toString("utf8") : resolved.kind === "tombstone" ? 410 : 404;
}

const base = packKey({ name: "documents", generation: 1 }, null, UNIT);
const patchOne = packKey({ name: "documents", generation: 1 }, 1, UNIT);

describe("a document past one request is served as pages", () => {
  beforeEach(() => {
    forgetPacks();
    vi.stubGlobal("caches", { default: colo() });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("answers page 1 on the PNU's own path and page n from the pages table, one member each", async () => {
    const objects = {
      [base]: writeDocuments([
        { key: WHOLE, pages: ['{"whole":true}'] },
        { key: PAGED, pages: ['{"page":1}', '{"page":2}', '{"page":3}'] },
        { key: LATER, pages: ['{"later":true}'] },
      ]),
    };
    expect(await answer(objects, PAGED, 1)).toBe('{"page":1}');
    expect(await answer(objects, PAGED, 2)).toBe('{"page":2}');
    expect(await answer(objects, PAGED, 3)).toBe('{"page":3}');
    expect(await answer(objects, PAGED, 4)).toBe(404);
    // The entries beside a paged one read as before, and a whole document has no page 2.
    expect(await answer(objects, WHOLE, 1)).toBe('{"whole":true}');
    expect(await answer(objects, LATER, 1)).toBe('{"later":true}');
    expect(await answer(objects, WHOLE, 2)).toBe(404);
  });

  it("takes every page from the pack that holds the entry, so pages of two bakes never mix", async () => {
    const objects = {
      [base]: writeDocuments([{ key: PAGED, pages: ['{"old":1}', '{"old":2}'] }]),
      // The newer patch holds the document whole: its old page 2 is no longer an answer.
      [patchOne]: writeDocuments([{ key: PAGED, pages: ['{"new":"whole"}'] }], 1),
    };
    expect(await answer(objects, PAGED, 1, [1])).toBe('{"new":"whole"}');
    expect(await answer(objects, PAGED, 2, [1])).toBe(404);
  });

  it("refuses a pages table that does not describe the entry's members", async () => {
    const disagrees = { [base]: writeDocuments([{ key: PAGED, pages: ['{"page":1}', '{"page":2}'], table: [5, 10] }]) };
    await expect(answer(disagrees, PAGED, 2)).rejects.toBeInstanceOf(PackFormatError);
    const past = writeDocuments([{ key: PAGED, pages: ['{"page":1}', '{"page":2}'] }]);
    const head = parseHead(past, "tag");
    const lengths = head?.pages.get(PAGED) ?? [];
    const overlong = { [base]: writeDocuments([{ key: PAGED, pages: ['{"page":1}', '{"page":2}'], table: [lengths[0] ?? 0, 4096] }]) };
    await expect(answer(overlong, PAGED, 2)).rejects.toBeInstanceOf(PackFormatError);
    for (const table of [[1], Array.from({ length: PAGES.max_pages + 1 }, () => 1), [1, 0], [1, POLICY.read_path.request_cpu_budget.document_max_bytes + 1]]) {
      expect(() => parseHead(writeDocuments([{ key: PAGED, pages: ['{"page":1}'], table }]), "tag"), JSON.stringify(table.length)).toThrow(PackFormatError);
    }
  });

  it("names page n as <pnu>/<n> for 2 to max_pages, one path a page", () => {
    const at = (path: string) => canonicalRequest(new URL(`https://buildings.example.test${GATEWAY.request_path.prefix}${path}`));
    expect(at(PAGED)).toMatchObject({ pnu: PAGED, page: 1 });
    expect(at(`${PAGED}/2`)).toMatchObject({ pnu: PAGED, page: 2 });
    expect(at(`${PAGED}/${PAGES.max_pages}`)).toMatchObject({ pnu: PAGED, page: PAGES.max_pages });
    for (const refused of [`${PAGED}/1`, `${PAGED}/02`, `${PAGED}/0`, `${PAGED}/${PAGES.max_pages + 1}`, `${PAGED}/`, `${PAGED}/2/3`, `${PAGED}/x`]) {
      expect(at(refused), refused).toBeNull();
    }
  });

  it("reads the publisher's paged golden pack (the Rust writer's bytes)", async () => {
    const golden = new Uint8Array(await readFile(new URL("format-paged.golden.pack", fixtures)));
    const head = parseHead(golden, "tag");
    if (head === null) throw new Error("the golden pack has no whole head");
    const lengths = head.pages.get(PAGED) ?? [];
    expect(lengths.length).toBe(3);
    const entry = findEntry(head, PAGED);
    if (entry === null) throw new Error("the paged entry is not in the golden index");
    expect(entry.length).toBe(lengths[0]);
    let at = head.bodyStart + entry.offset;
    for (const [i, length] of lengths.entries()) {
      expect(gunzipSync(golden.subarray(at, at + length)).toString("utf8")).toBe(`{"page":${i + 1}}`);
      at += length;
    }
  });
});
