import { readFile } from "node:fs/promises";

import type { Miniflare } from "miniflare";
import { afterEach, describe, expect, it } from "vitest";
import connectionContract from "../../../config/r2-connections.contract.json";
import { LANES, PAUSED, resolveLane } from "../src/lane";
import { subjectOfLane } from "../src/schemas";
import { startGateway } from "./miniflare";
import { placesKey, placesPack } from "./places";

// A lane written as a host and a kind is served by its host's Worker under its
// own paths: its own manifest, pack root, capabilities and edge copies. The pack bytes are the
// publisher's golden packs (section-packs.test.ts); PNUs sit in the repository-reserved synthetic
// namespace.
const PNU = "9999900000100000000";
const UNIT = "9999900000";
const PARCEL = connectionContract.parcel_by_pnu_gateway;
const PACK_POLICY = connectionContract.by_pnu_section_packs;
const RULE = connectionContract.by_pnu_lane_rule;
const ENERGY = LANES.find((lane) => lane.name === "parcel-energy");
const fixtures = new URL("fixtures/section-packs/", import.meta.url);

function manifest(unit: string, withPacks: boolean, generation = 1): string {
  // A lane the schema registry lists serves only its subject's strings.
  const subject = subjectOfLane(unit.replace(/-by-pnu$/, ""));
  const documentSchema = subject === null ? "foundation-platform.synthetic_by_pnu.v1" : `${subject.subject}.v1`;
  return `${JSON.stringify({
    schema_version: 2,
    unit,
    base_generation: 1,
    base_object_count: 0,
    document_schema_version: documentSchema,
    gold_table: "gold.synthetic",
    gold_iceberg_snapshot_id: "999990000000000001",
    reflected_gold_iceberg_snapshot_id: "999990000000000001",
    pnu_prefix_length: 5,
    patches: [],
    object_count: 0,
    published_at_utc: "2026-01-01T00:00:00Z",
    ...(withPacks
      ? {
          section_packs: {
            schema_version: PACK_POLICY.manifest_section_packs_schema_version,
            format_version: PACK_POLICY.format_version,
            unit_prefix_length: PACK_POLICY.unit_prefix_length,
            document_schema_version: documentSchema,
            gold_table: "gold.synthetic",
            reflected_gold_iceberg_snapshot_id: "999990000000000001",
            document_count: 2,
            sections: (unit === "parcel-by-pnu" ? PARCEL.section_packs.sections : ["documents"]).map((name) => ({
              name,
              generation,
              gold_iceberg_snapshot_id: "999990000000000001",
              document_count: 2,
              pack_count: 1,
              patch_floor: 0,
            })),
            patches: [],
          },
        }
      : {}),
  })}\n`;
}

describe("a kind lane on the parcel host", () => {
  let runtime: Miniflare | undefined;

  afterEach(async () => {
    await runtime?.dispose();
    runtime = undefined;
  });

  async function start(preview = false): Promise<Miniflare> {
    return startGateway("parcel", preview ? { env: "preview" } : {});
  }

  async function put(key: string, body: string | Uint8Array): Promise<void> {
    if (runtime === undefined) throw new Error("Miniflare did not start");
    await (await runtime.getR2Bucket(PARCEL.r2_binding)).put(key, body);
  }

  /// The parcel lane's served place index, which a kind lane finds a PNU's place in;
  /// the parcel lane serves no document here.
  async function places(): Promise<void> {
    await put(PARCEL.object_key.manifest_object, manifest("parcel-by-pnu", true));
    await put(placesKey(UNIT), placesPack([PNU]));
  }

  const pack = async () => new Uint8Array(await readFile(new URL("g1-documents.pack", fixtures)));
  const packKey = (root: string, generation = 1) => `${root}/documents/g${generation}/${UNIT}${PACK_POLICY.suffix}`;
  const read = (prefix: string) =>
    runtime!.dispatchFetch(`https://catalog.example.test${prefix}${PNU}`, { headers: { "Accept-Encoding": "gzip" } });

  it("derives the paths the publisher derives, for every test vector of the contract", () => {
    expect(RULE.test_vectors.length).toBeGreaterThan(0);
    for (const vector of RULE.test_vectors) {
      const host = connectionContract[vector.host as "parcel_by_pnu_gateway"];
      const lane = resolveLane(vector.lane, host, vector.kind);
      expect(lane.prefix).toBe(vector.request_prefix);
      expect(lane.capabilities).toBe(vector.capabilities);
      expect(lane.manifestObject).toBe(vector.manifest_object);
      expect(lane.packRoot).toBe(vector.pack_root);
    }
  });

  it("serves the energy lane from its own manifest and pack root, beside the parcel lane", async () => {
    expect(ENERGY).toBeDefined();
    runtime = await start();
    await places();
    await put(ENERGY!.manifestObject, manifest("parcel-energy-by-pnu", true));
    await put(packKey(ENERGY!.packRoot), await pack());
    const documents = JSON.parse(await readFile(new URL("documents.json", fixtures), "utf8")) as { base: Record<string, string> };
    const answer = await read(ENERGY!.prefix);
    expect(answer.status).toBe(200);
    expect(await answer.text()).toBe(documents.base[PNU]);
    // The parcel lane serves only its place index here: its own path holds no document, never the
    // energy answer.
    expect((await read(PARCEL.request_path.prefix)).status).toBe(404);
    const capabilities = await runtime.dispatchFetch(`https://catalog.example.test${ENERGY!.capabilities}`);
    expect(((await capabilities.json()) as { unit: string }).unit).toBe("parcel-energy-by-pnu");
  });

  it.each([...PAUSED])("refuses %s through generation %i with an answer nobody keeps, and serves the next", async (name, last) => {
    const lane = LANES.find((one) => one.name === name)!;
    for (const preview of [false, true]) {
      runtime = await start(preview);
      await places();
      for (const generation of [last, last + 1]) await put(packKey(lane.packRoot, generation), await pack());
      const ask = (query: string) => runtime!.dispatchFetch(`https://catalog.example.test${lane.prefix}${PNU}${query}`);
      await put(lane.manifestObject, manifest(lane.unit, true, last));
      for (const query of ["", `?packs=g${last}`, ...(preview ? [`?packs=g${last}-ra1`, "?packs=g1"] : [])]) {
        const answer = await ask(query);
        expect(answer.status, query).toBe(403);
        expect(answer.headers.get("Cache-Control")).toBe("no-store");
        expect(answer.headers.get(PACK_POLICY.read_path.outage_header)).toBe("paused");
        expect(await answer.text()).toBe("");
      }
      if (preview) expect((await ask(`?packs=g${last + 1}`)).status).toBe(200);
      await runtime.dispose();
      runtime = await start(preview);
      await places();
      await put(packKey(lane.packRoot, last + 1), await pack());
      await put(lane.manifestObject, manifest(lane.unit, true, last + 1));
      expect((await ask("")).status).toBe(200);
      await runtime.dispose();
      runtime = undefined;
    }
  });

  it("a preview serves a lane's unpublished generation before the lane has any manifest", async () => {
    // 2026-10-13: the zoning lane's first gate (b) read its preview 10,000 times and got 503 each
    // time; the preview read the (absent) manifest before it looked at the generation it was asked.
    runtime = await start(true);
    await places();
    await put(packKey(ENERGY!.packRoot), await pack());
    const documents = JSON.parse(await readFile(new URL("documents.json", fixtures), "utf8")) as { base: Record<string, string> };
    const preview = await runtime.dispatchFetch(`https://catalog.example.test${ENERGY!.prefix}${PNU}?packs=g1`, {
      headers: { "Accept-Encoding": "gzip" },
    });
    expect(preview.status).toBe(200);
    expect(await preview.text()).toBe(documents.base[PNU]);
    // The live route of the same lane is still an outage: nothing was published.
    expect((await read(ENERGY!.prefix)).status).toBe(503);
    await runtime.dispose();
    // A version that is not a preview never serves a named generation the manifest does not name.
    runtime = await start(false);
    await places();
    await put(packKey(ENERGY!.packRoot), await pack());
    const live = await runtime.dispatchFetch(`https://catalog.example.test${ENERGY!.prefix}${PNU}?packs=g1`);
    expect([404, 503]).toContain(live.status);
  });

  it("a probe run's token scopes the preview's edge copies, so each run's first read is an R2 read", async () => {
    // 2026-10-13: gate (b) timed the zoning lane's R2 reads against the parcel preview's answers,
    // 9,502 of 9,505 of them edge copies an earlier probe run had left.
    runtime = await start(true);
    await places();
    await put(packKey(ENERGY!.packRoot), await pack());
    const source = async (query: string) => {
      const response = await runtime!.dispatchFetch(`https://catalog.example.test${ENERGY!.prefix}${PNU}${query}`, {
        headers: { "Accept-Encoding": "gzip" },
      });
      expect(response.status).toBe(200);
      await response.arrayBuffer();
      return response.headers.get("server-timing") ?? "";
    };
    expect(await source("?packs=g1-ra1")).not.toContain("edge-answer");
    // The same run reads it again: its warm read is the edge copy.
    expect(await source("?packs=g1-ra1")).toContain("edge-answer");
    // A later run starts cold.
    expect(await source("?packs=g1-rb2")).not.toContain("edge-answer");
    // A token outside the grammar is no canonical request.
    const bad = await runtime.dispatchFetch(`https://catalog.example.test${ENERGY!.prefix}${PNU}?packs=g1-rX!`);
    expect(bad.status).toBe(404);
  });

  it("never answers one lane from another lane's packs or edge copies", async () => {
    runtime = await start();
    // Both lanes at the same generation, so their served states would share a bare fingerprint.
    await put(PARCEL.object_key.manifest_object, manifest("parcel-by-pnu", true));
    await put(ENERGY!.manifestObject, manifest("parcel-energy-by-pnu", true));
    await put(packKey(PARCEL.section_packs.root), await pack());
    await put(placesKey(UNIT), placesPack([PNU]));
    expect((await read(PARCEL.request_path.prefix)).status).toBe(200);
    expect((await read(PARCEL.request_path.prefix)).status).toBe(200);
    expect((await read(ENERGY!.prefix)).status).toBe(404);
  });

  it("is pack-only: an energy manifest without packs, or of another unit, is an outage", async () => {
    runtime = await start();
    await put(ENERGY!.manifestObject, manifest("parcel-energy-by-pnu", false));
    expect((await read(ENERGY!.prefix)).status).toBe(503);
    await runtime.dispose();
    runtime = await start();
    await put(ENERGY!.manifestObject, manifest("parcel-by-pnu", true));
    await put(packKey(ENERGY!.packRoot), await pack());
    expect((await read(ENERGY!.prefix)).status).toBe(503);
  });
});
