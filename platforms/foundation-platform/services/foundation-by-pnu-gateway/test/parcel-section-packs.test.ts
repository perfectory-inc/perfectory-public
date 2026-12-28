import { readFile } from "node:fs/promises";

import type { Miniflare } from "miniflare";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import connectionContract from "../../../config/r2-connections.contract.json";
import { packKey as packKeyOf } from "../src/packs";
import { startGateway, TEST_ALLOWED_ORIGIN } from "./miniflare";
import { keyOf, placeOf, placesKey, placesPack, putPlaces, writePack } from "./places";

// The parcel lane reads section packs with the same code as the building lane;
// these hold it to the parcel contract block: its pack root, its bindings, its manifest unit. The
// pack bytes are the publisher's golden packs (section-packs.test.ts): the read path never looks
// at a member's content. PNUs sit in the repository-reserved synthetic namespace.
const PNU_A = "9999900000100000000";
const UNIT = "9999900000";
const GATEWAY = connectionContract.parcel_by_pnu_gateway;
const BUILDING = connectionContract.building_by_pnu_gateway;
const PACKS = GATEWAY.section_packs;
const PACK_POLICY = connectionContract.by_pnu_section_packs;
const R2_BINDING = GATEWAY.r2_binding;
const fixtures = new URL("fixtures/section-packs/", import.meta.url);

const packKey = (root: string) => `${root}/documents/g1/${UNIT}${PACK_POLICY.suffix}`;
const url = (query = "") => `https://catalog.example.test${GATEWAY.request_path.prefix}${PNU_A}${query}`;

function manifest(withPacks: boolean, editions?: Record<string, string>, packPatches: object[] = []): string {
  return `${JSON.stringify({
    schema_version: 2,
    unit: "parcel-by-pnu",
    base_generation: 7,
    base_object_count: 1,
    document_schema_version: "foundation-platform.parcel_by_pnu_profile.v2",
    gold_table: "gold.parcel_panel",
    gold_iceberg_snapshot_id: "999990000000000001",
    reflected_gold_iceberg_snapshot_id: "999990000000000001",
    pnu_prefix_length: 5,
    patches: [],
    object_count: 1,
    published_at_utc: "2026-01-01T00:00:00Z",
    ...(withPacks
      ? {
          section_packs: {
            schema_version: PACK_POLICY.manifest_section_packs_schema_version,
            format_version: PACK_POLICY.format_version,
            unit_prefix_length: PACK_POLICY.unit_prefix_length,
            document_schema_version: "foundation-platform.parcel_by_pnu_profile.v2",
            gold_table: "gold.parcel_panel",
            reflected_gold_iceberg_snapshot_id: "999990000000000001",
            reflected_editions: editions,
            document_count: 2,
            sections: PACKS.sections.map((name) => ({
              name,
              generation: 1,
              gold_iceberg_snapshot_id: "999990000000000001",
              document_count: 2,
              pack_count: 1,
              patch_floor: 0,
            })),
            patches: packPatches,
          },
        }
      : {}),
  })}\n`;
}

describe("foundation parcel gateway section packs", () => {
  let runtime: Miniflare | undefined;
  let documents: { base: Record<string, string> };

  async function start(
    bindings: Record<string, string> = {},
    packRoot = PACKS.root,
    outbound?: (url: string) => Promise<Response>,
  ): Promise<Miniflare> {
    const started = await startGateway("parcel", { bindings, ...(outbound === undefined ? {} : { outbound }) });
    const bucket = await started.getR2Bucket(R2_BINDING);
    await bucket.put(packKey(packRoot), new Uint8Array(await readFile(new URL("g1-documents.pack", fixtures))));
    // The lane's own place index, beside its documents.
    await putPlaces(bucket, [PNU_A], false);
    return started;
  }

  async function serve(withPacks: boolean, editions?: Record<string, string>): Promise<void> {
    if (runtime === undefined) throw new Error("Miniflare did not start");
    await (await runtime.getR2Bucket(R2_BINDING)).put(GATEWAY.object_key.manifest_object, manifest(withPacks, editions));
  }

  beforeEach(async () => {
    documents = JSON.parse(await readFile(new URL("documents.json", fixtures), "utf8")) as typeof documents;
  });

  afterEach(async () => {
    await runtime?.dispose();
  });

  it("reads the parcel pack root and hands out the stored member", async () => {
    runtime = await start();
    await serve(true);
    const answer = await runtime.dispatchFetch(url(), { headers: { "Accept-Encoding": "gzip" } });
    expect(answer.status).toBe(200);
    expect(await answer.text()).toBe(documents.base[PNU_A]);
  });

  it("says which edition of each source the documents reflect, and no day it does not know", async () => {
    runtime = await start();
    await serve(true, { land_use_plan: "2026-12-09", land_characteristic: "unknown" });
    const answer = await runtime.dispatchFetch(url(), { headers: { Origin: TEST_ALLOWED_ORIGIN } });
    expect(answer.headers.get("X-Data-Through")).toBe("land_use_plan=2026-12-09");
    expect(answer.headers.get("Access-Control-Expose-Headers")).toBe("ETag, X-Data-Through");
    await runtime.dispose();
    runtime = await start();
    await serve(true);
    expect((await runtime.dispatchFetch(url())).headers.get("X-Data-Through")).toBeNull();
  });

  it("never reads the building lane's packs", async () => {
    expect(PACKS.root).not.toBe(BUILDING.section_packs.root);
    runtime = await start({}, BUILDING.section_packs.root);
    await serve(true);
    expect((await runtime.dispatchFetch(url())).status).toBe(404);
  });

  it("serves an unpublished generation only on a preview version, by the parcel bindings", async () => {
    runtime = await start();
    await serve(false);
    expect((await runtime.dispatchFetch(url("?packs=g1"))).status).toBe(404);
    await runtime.dispose();
    runtime = await start({ [PACKS.preview_binding]: "true" });
    await serve(false);
    const preview = await runtime.dispatchFetch(url("?packs=g1"));
    expect(preview.status).toBe(200);
    expect(await preview.text()).toBe(documents.base[PNU_A]);
  });

  // The lane is pack-only. Its per-PNU objects are still in R2 (never deleted
  // without the owner) but hold an older document; the retired serving binding switches nothing.
  it.each([
    ["live", {}],
    ["preview", { [PACKS.preview_binding]: "true" }],
    ["retired binding off", { FOUNDATION_PLATFORM_PARCEL_PACK_SERVING: "off" }],
  ])("is pack-only: an object is never read, with or without packs (%s)", async (_label, bindings) => {
    expect(GATEWAY.pack_only).toBe(true);
    runtime = await start(bindings);
    const object = `{"pnu":"${PNU_A}","served_by":"objects"}\n`;
    await (await runtime.getR2Bucket(R2_BINDING)).put(
      `${GATEWAY.object_key.root}/v7/${PNU_A}${GATEWAY.object_key.suffix}`,
      object,
    );
    await serve(true);
    expect(await (await runtime.dispatchFetch(url())).text()).toBe(documents.base[PNU_A]);
    await runtime.dispose();
    runtime = await start(bindings);
    await (await runtime.getR2Bucket(R2_BINDING)).put(
      `${GATEWAY.object_key.root}/v7/${PNU_A}${GATEWAY.object_key.suffix}`,
      object,
    );
    await serve(false);
    const outage = await runtime.dispatchFetch(url());
    expect(outage.status).toBe(503);
    expect(outage.headers.get("cache-control")).toBe("no-store");
  });

  /// Serves the generation under one patch of `units` (its documents) and `places` (its numbers).
  async function servePatch(units: string[], places: string[], packs: Record<string, Uint8Array>): Promise<Miniflare> {
    const started = await start();
    const bucket = await started.getR2Bucket(R2_BINDING);
    for (const [section, pack] of Object.entries(packs)) {
      await bucket.put(packKeyOf({ name: section, generation: 1 }, 1, UNIT, PACKS.root), pack);
    }
    const patch = {
      patch: 1,
      gold_iceberg_snapshot_id: "999990000000000002",
      upserted: units.length,
      deleted: 0,
      units,
      index_units: { places },
    };
    await bucket.put(GATEWAY.object_key.manifest_object, manifest(true, undefined, [patch]));
    return started;
  }
  const NEW_NUMBER = "9999900000100990000";
  const at = (pnu: string) => `https://catalog.example.test${GATEWAY.request_path.prefix}${pnu}`;

  it("a patch of numbers alone names a new number of a place, whose document answers it", async () => {
    runtime = await servePatch([], [UNIT], { places: placesPack([NEW_NUMBER], { [NEW_NUMBER]: placeOf(PNU_A) }) });
    const answer = await runtime.dispatchFetch(at(NEW_NUMBER));
    expect(answer.status).toBe(200);
    expect(await answer.text()).toBe(documents.base[PNU_A]);
    expect((await runtime.dispatchFetch(url())).status).toBe(200);
  });

  it("a patch of documents alone leaves the numbers as they are", async () => {
    const page = `{"pnu":"${PNU_A}","patched":true}`;
    const pack = writePack([{ key: keyOf(PNU_A), pages: [page] }], { lane: "parcel-by-pnu", unit: UNIT, patch: 1, goldTable: "gold.parcel_panel" });
    runtime = await servePatch([UNIT], [], { documents: pack });
    const answer = await runtime.dispatchFetch(url());
    expect(answer.status).toBe(200);
    expect(await answer.text()).toBe(page);
  });

  it("a number whose place has no document is not found, and a patch of nothing is an outage", async () => {
    runtime = await servePatch([], [UNIT], { places: placesPack([NEW_NUMBER]) });
    expect((await runtime.dispatchFetch(at(NEW_NUMBER))).status).toBe(404);
    await runtime.dispose();
    runtime = await servePatch([], [], {});
    expect((await runtime.dispatchFetch(url())).status).toBe(503);
  });

  it("a number no place ever had is asked for under the code the registry knows its dong by, once a dong", async () => {
    const former = "9999900099";
    const asked: string[] = [];
    runtime = await start({}, PACKS.root, async (url) => {
      const dong = new URL(url).searchParams.get("codes") ?? "";
      asked.push(dong);
      return Response.json({
        found: [{ asked: dong, region: null, former_code: null, registered_codes: dong === former ? [UNIT] : [] }],
      });
    });
    await serve(true);
    const lot = PNU_A.slice(UNIT.length);
    const answer = await runtime.dispatchFetch(at(`${former}${lot}`));
    expect(answer.status).toBe(200);
    expect(await answer.text()).toBe(documents.base[PNU_A]);
    expect((await runtime.dispatchFetch(at(`${former}${NEW_NUMBER.slice(UNIT.length)}`))).status).toBe(404);
    expect((await runtime.dispatchFetch(url())).status).toBe(200);
    expect(asked).toEqual([former]);
  });

  it("a number two places have under the codes the registry knows its dong by names neither", async () => {
    const [former, second] = ["9999900099", "9999900001"];
    runtime = await start({}, PACKS.root, async () =>
      Response.json({ found: [{ asked: former, region: null, former_code: null, registered_codes: [UNIT, second] }] }),
    );
    const under = (dong: string, pnu: string) => `${dong}${pnu.slice(UNIT.length)}`;
    const bucket = await runtime.getR2Bucket(R2_BINDING);
    const held = { [NEW_NUMBER]: placeOf(PNU_A), [under(second, NEW_NUMBER)]: placeOf(PNU_A) };
    for (const dong of [UNIT, second]) {
      await bucket.put(placesKey(dong), placesPack([under(dong, PNU_A), under(dong, NEW_NUMBER)], held));
    }
    await serve(true);
    expect((await runtime.dispatchFetch(at(under(former, PNU_A)))).status).toBe(404);
    const answer = await runtime.dispatchFetch(at(under(former, NEW_NUMBER)));
    expect(await answer.text()).toBe(documents.base[PNU_A]);
  });

  it("a pack whose keys are of another shape is an outage, never an absence", async () => {
    const pack = writePack([{ key: `${keyOf(PNU_A)}${PNU_A}`, pages: ["{}"] }], { lane: "parcel-by-pnu", unit: UNIT, patch: 1 });
    runtime = await servePatch([UNIT], [], { documents: pack });
    const answer = await runtime.dispatchFetch(url());
    expect([answer.status, answer.headers.get(PACK_POLICY.read_path.outage_header)]).toEqual([503, "pack-inconsistent"]);
  });

  it("refuses the building lane's schema query", async () => {
    runtime = await start();
    await serve(true);
    expect(GATEWAY.request_path.accepted_queries).toEqual([]);
    expect((await runtime.dispatchFetch(url("?schema=2"))).status).toBe(404);
  });
});
