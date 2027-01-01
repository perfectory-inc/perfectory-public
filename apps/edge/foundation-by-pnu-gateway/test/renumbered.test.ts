import { readFile } from "node:fs/promises";

import type { Miniflare } from "miniflare";
import { afterEach, describe, expect, it } from "vitest";

import connectionContract from "../../../../config/r2-connections.contract.json";
import { packPolicy, PNU_KEYED_FORMAT } from "../src/lane";
import { startGateway } from "./miniflare";

const GATEWAY = connectionContract.building_by_pnu_gateway;
const PACKS = GATEWAY.section_packs;
const fixtures = new URL("fixtures/section-packs-format-1/", import.meta.url);
/// The dong the golden pack was written for, and two that have none of their own.
const HELD = "9999900000";
const OTHER = "9999900099";
const THIRD = "9999900098";
const LOT = "100000000";
const UNKNOWN_LOT = "100020000";

const manifest = JSON.stringify({
  schema_version: 2,
  unit: "building-by-pnu",
  base_generation: 7,
  base_object_count: 2,
  document_schema_version: "foundation-platform.building_by_pnu_profile.v4",
  gold_table: "gold.building_panel",
  gold_iceberg_snapshot_id: "999990000000000001",
  reflected_gold_iceberg_snapshot_id: "999990000000000001",
  pnu_prefix_length: 5,
  patches: [],
  object_count: 2,
  published_at_utc: "2026-01-01T00:00:00Z",
  section_packs: {
    schema_version: packPolicy.manifest_section_packs_schema_version,
    format_version: PNU_KEYED_FORMAT,
    unit_prefix_length: packPolicy.unit_prefix_length,
    document_schema_version: "foundation-platform.building_by_pnu_profile.v4",
    gold_table: "gold.building_panel",
    reflected_gold_iceberg_snapshot_id: "999990000000000001",
    document_count: 2,
    sections: PACKS.sections.map((name) => ({
      name,
      generation: 1,
      gold_iceberg_snapshot_id: "999990000000000001",
      document_count: 2,
      pack_count: 1,
      patch_floor: 0,
    })),
    patches: [],
  },
});

interface Region {
  region: { legal_dong_code: string } | null;
  former_code?: string | null;
}

describe("a parcel whose dong was renumbered", () => {
  let runtime: Miniflare | undefined;
  let asked: string[] = [];

  /// The gateway over the golden pack kept under `dongs`, with what the API says of a code.
  async function serve(says: (code: string) => Region | number, dongs: string[] = [HELD]): Promise<void> {
    asked = [];
    runtime = await startGateway("building", {
      outbound: async (url) => {
        const { origin, pathname, searchParams } = new URL(url);
        expect(`${origin}${pathname}`).toBe(`https://${GATEWAY.public_hostname}/v1/regions:lookup`);
        const code = searchParams.get("codes") ?? "";
        asked.push(code);
        const said = says(code);
        return typeof said === "number" ? new Response(null, { status: said }) : Response.json({ found: [{ asked: code, ...said }] });
      },
    });
    const bucket = await runtime.getR2Bucket(GATEWAY.r2_binding);
    const pack = new Uint8Array(await readFile(new URL(`g1-${PACKS.anchor_section}.pack`, fixtures)));
    for (const dong of dongs) await bucket.put(`${PACKS.root}/${PACKS.anchor_section}/g1/${dong}${packPolicy.suffix}`, pack);
    await bucket.put(GATEWAY.object_key.manifest_object, manifest);
  }

  async function get(pnu: string) {
    if (runtime === undefined) throw new Error("Miniflare did not start");
    const answer = await runtime.dispatchFetch(`https://buildings.example.test${GATEWAY.request_path.prefix}${pnu}`);
    return { status: answer.status, body: await answer.text() };
  }

  const document = async () =>
    (JSON.parse(await readFile(new URL("documents.json", fixtures), "utf8")) as { base: Record<string, string> }).base[`${HELD}${LOT}`];

  afterEach(async () => {
    await runtime?.dispose();
    runtime = undefined;
  });

  it("answers today's number with the document baked under the former one, asking once a dong", async () => {
    await serve((code) => ({ region: { legal_dong_code: code }, former_code: HELD }));
    expect(await get(`${OTHER}${LOT}`)).toMatchObject({ status: 200, body: await document() });
    expect((await get(`${OTHER}${UNKNOWN_LOT}`)).status).toBe(404);
    expect(asked).toEqual([OTHER]);
  });

  it("answers the former number with the document baked under today's", async () => {
    await serve(() => ({ region: { legal_dong_code: HELD }, former_code: OTHER }));
    expect(await get(`${OTHER}${LOT}`)).toMatchObject({ status: 200, body: await document() });
  });

  it("answers a number with its own document first, asking nobody, though both codes have packs", async () => {
    await serve(() => 500, [HELD, OTHER]);
    expect(await get(`${HELD}${LOT}`)).toMatchObject({ status: 200, body: await document() });
    expect(asked).toEqual([]);
  });

  it("never answers with another dong's pack, under its own name or as the other code", async () => {
    await serve((code) => ({ region: { legal_dong_code: code }, former_code: code === OTHER ? THIRD : null }), [THIRD]);
    expect(await get(`${OTHER}${LOT}`)).toMatchObject({ status: 404, body: "" });
    expect(await get(`${THIRD}${LOT}`)).toMatchObject({ status: 404, body: "" });
  });

  it("a dong with one code has no other document, and is asked about once", async () => {
    await serve((code) => ({ region: { legal_dong_code: code }, former_code: null }));
    for (const lot of [LOT, UNKNOWN_LOT]) expect((await get(`${OTHER}${lot}`)).status).toBe(404);
    expect(asked).toEqual([OTHER]);
  });

  it("no answer about the code leaves the absence as it was, and is asked again", async () => {
    await serve(() => 503);
    for (const lot of [LOT, UNKNOWN_LOT]) expect((await get(`${OTHER}${lot}`)).status).toBe(404);
    expect(asked).toEqual([OTHER, OTHER]);
  });

  it("an API that does not say the former code yet is asked again", async () => {
    await serve((code) => ({ region: { legal_dong_code: code } }));
    for (const lot of [LOT, UNKNOWN_LOT]) expect((await get(`${OTHER}${lot}`)).status).toBe(404);
    expect(asked).toEqual([OTHER, OTHER]);
  });
});
