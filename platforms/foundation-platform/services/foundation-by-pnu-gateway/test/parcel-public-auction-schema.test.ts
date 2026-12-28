import { readFile } from "node:fs/promises";

import type { Miniflare } from "miniflare";
import { afterEach, describe, expect, it } from "vitest";
import connectionContract from "../../../config/r2-connections.contract.json";
import registry from "../../../contracts/schema-registry/registry.json";
import { LANES } from "../src/lane";
import { recordsReadableDocuments, subjectOfLane } from "../src/schemas";
import { startGateway } from "./miniflare";
import { putPlaces } from "./places";

// 2026-10-27..29: the public auction document went from v1 to v2 (an optional media
// index per round) and every reader that held its own copy of the version string broke on its own.
// This Worker takes the subject's majors from the bundled registry: any revision of a major it
// reads is served. A lane published in a major or a pack format it does not read is served from the
// state before that change; with none kept it is an outage, which the deploy's edge probe refuses. PNUs
// sit in the repository-reserved synthetic namespace.
const PNU = "9999900000100000000";
const UNIT = "9999900000";
const PACK_POLICY = connectionContract.by_pnu_section_packs;
const AUCTION = LANES.find((lane) => lane.name === "parcel-public-auction");
const SUBJECT = registry.subjects.find((subject) => subject.owner.lane === "parcel-public-auction")!.subject;
const fixtures = new URL("fixtures/section-packs/", import.meta.url);

function manifest(documentSchema: string, patchSchema?: string, format: number = PACK_POLICY.format_version): string {
  return `${JSON.stringify({
    schema_version: 2,
    unit: "parcel-public-auction-by-pnu",
    base_generation: 1,
    base_object_count: 0,
    document_schema_version: documentSchema,
    gold_table: "gold.parcel_public_auction",
    gold_iceberg_snapshot_id: "999990000000000001",
    reflected_gold_iceberg_snapshot_id: "999990000000000001",
    pnu_prefix_length: 5,
    patches: [],
    object_count: 0,
    published_at_utc: "2026-01-01T00:00:00Z",
    section_packs: {
      schema_version: PACK_POLICY.manifest_section_packs_schema_version,
      format_version: format,
      unit_prefix_length: PACK_POLICY.unit_prefix_length,
      document_schema_version: documentSchema,
      gold_table: "gold.parcel_public_auction",
      reflected_gold_iceberg_snapshot_id: "999990000000000001",
      document_count: 2,
      sections: [{ name: "documents", generation: 1, gold_iceberg_snapshot_id: "999990000000000001", document_count: 2, pack_count: 1, patch_floor: 0 }],
      patches:
        patchSchema === undefined
          ? []
          : [{ patch: 1, units: ["9999999999"], upserted: 0, deleted: 0, document_schema_version: patchSchema }],
    },
  })}\n`;
}

describe("the public auction subject's majors come from the registry", () => {
  let runtime: Miniflare | undefined;

  afterEach(async () => {
    await runtime?.dispose();
    runtime = undefined;
  });

  it("reads every string of major 1, the legacy v2 among them, and nothing else", () => {
    const subject = subjectOfLane("parcel-public-auction");
    expect(subject?.subject).toBe(SUBJECT);
    expect([...(subject?.strings ?? [])]).toEqual([`${SUBJECT}.v1`, `${SUBJECT}.v2`]);
    // A later revision of major 1 carries `<subject>.v1`: no reader here changes for it.
    expect(recordsReadableDocuments("parcel-public-auction", { document_schema_version: `${SUBJECT}.v1` })).toBe(true);
    expect(recordsReadableDocuments("parcel-public-auction", { document_schema_version: `${SUBJECT}.v2` })).toBe(true);
    expect(
      recordsReadableDocuments("parcel-public-auction", {
        document_schema_version: `${SUBJECT}.v2`,
        patches: [{ document_schema_version: `${SUBJECT}.v3` }],
      }),
    ).toBe(false);
    expect(recordsReadableDocuments("parcel-public-auction", {})).toBe(false);
    // A host lane the registry does not list yet keeps its earlier mechanism.
    expect(subjectOfLane("building")).toBeNull();
    expect(recordsReadableDocuments("building", { document_schema_version: "anything" })).toBe(true);
  });

  it("serves a major it reads, and the state before a change it does not read", async () => {
    expect(AUCTION).toBeDefined();
    const pack = new Uint8Array(await readFile(new URL("g1-documents.pack", fixtures)));
    const readable = manifest(`${SUBJECT}.v1`);
    const unreadable = manifest(`${SUBJECT}.v2`, `${SUBJECT}.v3`);
    const held = JSON.stringify({ ...JSON.parse(readable), hold: { reason: "a bad bake", since: "2026-01-02T00:00:00Z" } });
    for (const [name, live, before, status, outage] of [
      ["an alias", manifest(`${SUBJECT}.v2`), undefined, 200, null],
      ["its own major", manifest(`${SUBJECT}.v1`, `${SUBJECT}.v1`), undefined, 200, null],
      ["a state a rollback holds", held, undefined, 200, null],
      // 2026-12-19: the 실거래 lane, published in the previous major, with nothing before it kept.
      ["another major alone", unreadable, undefined, 503, "manifest-invalid"],
      ["another major", unreadable, readable, 200, null],
      ["another pack format", manifest(`${SUBJECT}.v1`, undefined, PACK_POLICY.format_version + 1), readable, 200, null],
      ["another major over another", unreadable, unreadable, 503, "manifest-invalid"],
      // Bytes that make no sense are an outage, never yesterday's documents.
      ["a corrupt manifest", "not json", readable, 503, "manifest-invalid"],
      ["a lane never published", undefined, undefined, 503, "manifest-absent"],
    ] as const) {
      runtime = await startGateway("parcel");
      const bucket = await runtime.getR2Bucket(connectionContract.parcel_by_pnu_gateway.r2_binding);
      if (live !== undefined) await bucket.put(AUCTION!.manifestObject, live);
      if (before !== undefined) await bucket.put(`${AUCTION!.manifestHistoryDir}/before-change.json`, before);
      await bucket.put(`${AUCTION!.packRoot}/documents/g1/${UNIT}${PACK_POLICY.suffix}`, pack);
      await putPlaces(bucket, [PNU]);
      const response = await runtime.dispatchFetch(`https://catalog.example.test${AUCTION!.prefix}${PNU}`, {
        headers: { "Accept-Encoding": "gzip" },
      });
      expect([response.status, response.headers.get(PACK_POLICY.read_path.outage_header)], name).toEqual([status, outage]);
      await runtime.dispose();
      runtime = undefined;
    }
  });

  it("names the documents it reads, which a rollback asks before it steps back to others", async () => {
    runtime = await startGateway("parcel");
    const answer = await runtime.dispatchFetch(`https://catalog.example.test${AUCTION!.capabilities}`);
    expect(((await answer.json()) as { document_schema_versions: unknown }).document_schema_versions).toEqual([
      `${SUBJECT}.v1`,
      `${SUBJECT}.v2`,
    ]);
  });
});
