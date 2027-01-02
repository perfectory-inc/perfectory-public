import { readFile } from "node:fs/promises";

import type { Miniflare } from "miniflare";
import { afterEach, describe, expect, it } from "vitest";

import connectionContract from "../../../../config/r2-connections.contract.json";
import { packPolicy, PNU_KEYED_FORMAT } from "../src/lane";
import { findEntry, fnv1a32, parseHead, partUnit } from "../src/packs";
import { startGateway } from "./miniflare";
import { parcelManifest, putPlaces } from "./places";

// Packs of the format before the place key, which every list served before the first edition switch names. The golden
// packs are the publisher's of that format. This file, `renumbered.test.ts` and their fixtures go with the format.
const GATEWAY = connectionContract.building_by_pnu_gateway;
const PARCEL = connectionContract.parcel_by_pnu_gateway;
const PACKS = GATEWAY.section_packs;
const DONG = "9999900000";
const PNU_A = `${DONG}100000000`;
const PNU_B = `${DONG}100010000`;
const BUILDING = "a".repeat(36);
const former = new URL("fixtures/section-packs-format-1/", import.meta.url);
const placed = new URL("fixtures/section-packs/", import.meta.url);

const bytesOf = async (name: string, fixtures: URL) => new Uint8Array(await readFile(new URL(name, fixtures)));
const documentsOf = async (fixtures: URL) =>
  JSON.parse(await readFile(new URL("documents.json", fixtures), "utf8")) as Record<"base" | "patched", Record<string, string>>;

/// The building lane's list of generation `generation`, in packs of `format`.
function list(format: number, generation: number, units: string[] = []): string {
  const schema = "foundation-platform.building_by_pnu_profile.v4";
  return JSON.stringify({
    schema_version: 2,
    unit: "building-by-pnu",
    base_generation: 7,
    base_object_count: 2,
    document_schema_version: schema,
    gold_table: "gold.building_panel",
    gold_iceberg_snapshot_id: "999990000000000001",
    reflected_gold_iceberg_snapshot_id: "999990000000000001",
    pnu_prefix_length: 5,
    patches: [],
    object_count: 2,
    published_at_utc: "2026-01-01T00:00:00Z",
    section_packs: {
      schema_version: packPolicy.manifest_section_packs_schema_version,
      format_version: format,
      unit_prefix_length: packPolicy.unit_prefix_length,
      document_schema_version: schema,
      sections: [{ name: PACKS.anchor_section, generation, patch_floor: 0 }],
      patches: units.length === 0 ? [] : [{ patch: 1, units }],
    },
  });
}

describe("packs keyed by number", () => {
  let runtime: Miniflare | undefined;

  async function start() {
    runtime = await startGateway("building");
    const bucket = await runtime.getR2Bucket(GATEWAY.r2_binding);
    const key = (generation: number, patch = "") =>
      `${PACKS.root}/${PACKS.anchor_section}/g${generation}/${patch}${DONG}${packPolicy.suffix}`;
    await bucket.put(key(1), await bytesOf("g1-documents.pack", former));
    await bucket.put(key(1, "p1/"), await bytesOf("g1-p1-documents.pack", former));
    await bucket.put(key(2), await bytesOf("g1-documents.pack", placed));
    const get = async (pnu: string) => {
      const answer = await runtime!.dispatchFetch(`https://buildings.example.test${GATEWAY.request_path.prefix}${pnu}`);
      return { status: answer.status, body: await answer.text() };
    };
    return { bucket, get };
  }

  afterEach(async () => {
    await runtime?.dispose();
    runtime = undefined;
  });

  it("answer by the number alone, a patch over its base, with no index of places", async () => {
    const { bucket, get } = await start();
    await bucket.put(GATEWAY.object_key.manifest_object, list(PNU_KEYED_FORMAT, 1, [DONG]));
    expect(await get(PNU_A)).toEqual({ status: 200, body: (await documentsOf(former)).patched[PNU_A] });
    const deleted = await get(PNU_B);
    expect([deleted.status, JSON.parse(deleted.body)]).toEqual([404, { error: "deleted", pnu: PNU_B }]);
  });

  it("are served on while the lane's list is keyed by place and the parcel lane's has no places yet", async () => {
    const { bucket, get } = await start();
    await bucket.put(`${GATEWAY.object_key.manifest_history_dir}/before-change.json`, list(PNU_KEYED_FORMAT, 1));
    await bucket.put(GATEWAY.object_key.manifest_object, list(packPolicy.format_version, 2));
    const parcel = JSON.parse(parcelManifest()) as { section_packs: { format_version: number; sections: { name: string }[] } };
    parcel.section_packs.format_version = PNU_KEYED_FORMAT;
    parcel.section_packs.sections = parcel.section_packs.sections.filter(({ name }) => name === PACKS.anchor_section);
    await bucket.put(PARCEL.object_key.manifest_object, JSON.stringify(parcel));
    expect(await get(PNU_A)).toEqual({ status: 200, body: (await documentsOf(former)).base[PNU_A] });
    await runtime?.dispose();

    const placedNow = await start();
    await placedNow.bucket.put(GATEWAY.object_key.manifest_object, list(packPolicy.format_version, 2));
    await putPlaces(placedNow.bucket, [PNU_A]);
    expect(await placedNow.get(PNU_A)).toEqual({ status: 200, body: (await documentsOf(placed)).base[PNU_A] });
  });

  it("hold a PNU, or a PNU and its suffix at the length the pack states", async () => {
    const byNumber = parseHead(await bytesOf("format.golden.pack", former), "");
    if (byNumber === null) throw new Error("the golden head is incomplete");
    expect(findEntry(byNumber, PNU_A)?.state).toBe(1);
    expect(findEntry(byNumber, PNU_B)).toMatchObject({ state: 2, length: 0 });
    const wide = parseHead(await bytesOf("format-wide-key.golden.pack", former), "");
    if (wide === null) throw new Error("the golden head is incomplete");
    expect(findEntry(wide, `${PNU_A}${BUILDING}`)?.state).toBe(1);
    expect(findEntry(wide, PNU_A)).toBeNull();
  });

  it("are in the part of their whole key", () => {
    const parts = new Map([[DONG, 1000]]);
    for (const key of [PNU_A, `${PNU_A}${BUILDING}`]) {
      expect(partUnit(parts, DONG.length, key)).toBe(`${DONG}-${fnv1a32(key) % 1000}`);
    }
  });
});
