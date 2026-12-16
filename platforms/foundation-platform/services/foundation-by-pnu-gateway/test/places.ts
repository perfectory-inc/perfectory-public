import { gzipSync } from "node:zlib";

import connectionContract from "../../../config/r2-connections.contract.json";
import { packKey, placeKey } from "../src/packs";

// The place index the gateways find a request's place in (root ADR-0646 §6.2), as tests stand it
// up: every synthetic PNU is its own place, named by its last 12 digits (as the publisher's tests
// name it), of the PNU's own dong. PNUs sit in the repository-reserved synthetic namespace
// (scripts/guard/public-fixture-safety.py).
const POLICY = connectionContract.by_pnu_section_packs;
const PARCEL = connectionContract.parcel_by_pnu_gateway;
const UNIT_LENGTH = POLICY.unit_prefix_length;

/// The synthetic place of `pnu`.
export function placeOf(pnu: string): string {
  return `99999999-9999-5999-9999-${pnu.slice(7)}`;
}

/// The pack key of `pnu`'s document (and the lane's `suffix`): its dong, its place, the key.
export function keyOf(pnu: string, suffix = ""): string {
  return placeKey(pnu.slice(0, UNIT_LENGTH), placeOf(pnu), `${pnu}${suffix}`);
}

export interface Written {
  key: string;
  pages: string[];
  /// A pages table to write instead of the true one (a corrupt pack).
  table?: number[];
  tombstone?: boolean;
}

export interface Identity {
  lane?: string;
  section?: string;
  unit: string;
  patch?: number | null;
  goldTable?: string;
  /// The header's superseded table (root ADR-0646 §6.3).
  superseded?: Record<string, string>;
}

/// A pack as the publisher's `PackWriter` lays it out: prefix, header, index (each key, then its
/// offset, length and state), then each key's members back to back; a key of more than one page
/// is named in the header's pages table. `entries` are in key order, every key one length.
export function writePack(entries: Written[], identity: Identity): Uint8Array {
  const encoder = new TextEncoder();
  const keyLength = encoder.encode(entries[0]?.key ?? "").length;
  const entryBytes = keyLength + 9;
  const members = entries.map((entry) =>
    entry.tombstone === true ? [] : entry.pages.map((page) => new Uint8Array(gzipSync(encoder.encode(page)))),
  );
  const index = new Uint8Array(entries.length * entryBytes);
  const view = new DataView(index.buffer);
  const pages: Record<string, number[]> = {};
  let offset = 0;
  for (const [i, entry] of entries.entries()) {
    const own = members[i] ?? [];
    index.set(encoder.encode(entry.key), i * entryBytes);
    view.setUint32(i * entryBytes + keyLength, entry.tombstone === true ? 0 : offset, true);
    view.setUint32(i * entryBytes + keyLength + 4, own[0]?.length ?? 0, true);
    index[i * entryBytes + keyLength + 8] = entry.tombstone === true ? 2 : 1;
    if (own.length > 1 || entry.table !== undefined) pages[entry.key] = entry.table ?? own.map((member) => member.length);
    offset += own.reduce((total, member) => total + member.length, 0);
  }
  const tombstones = entries.filter((entry) => entry.tombstone === true).length;
  const superseded = identity.superseded ?? {};
  const header = encoder.encode(
    JSON.stringify({
      format_version: POLICY.format_version,
      lane: identity.lane ?? "building-by-pnu",
      section: identity.section ?? "documents",
      generation: 1,
      patch: identity.patch ?? null,
      unit: identity.unit,
      gold_table: identity.goldTable ?? "gold.building_panel",
      gold_iceberg_snapshot_id: "999990000000000001",
      compression: "gzip",
      key_length: keyLength,
      entry_count: entries.length,
      document_count: entries.length - tombstones,
      tombstone_count: tombstones,
      index_length: index.length,
      body_length: offset,
      body_sha256: "0".repeat(64),
      ...(Object.keys(pages).length === 0 ? {} : { pages }),
      ...(Object.keys(superseded).length === 0 ? {} : { superseded }),
    }),
  );
  const pack = new Uint8Array(20 + header.length + index.length + offset);
  pack.set(encoder.encode(POLICY.magic), 0);
  const prefix = new DataView(pack.buffer);
  prefix.setUint16(8, POLICY.format_version, true);
  prefix.setUint32(12, header.length, true);
  prefix.setUint32(16, index.length, true);
  pack.set(header, 20);
  pack.set(index, 20 + header.length);
  let at = 20 + header.length + index.length;
  for (const member of members.flat()) {
    pack.set(member, at);
    at += member.length;
  }
  return pack;
}

/// The parcel lane's `places` pack of one dong naming each of `pnus` (of that dong) under its
/// synthetic place; `places` names another place for a PNU.
export function placesPack(pnus: string[], places: Record<string, string> = {}): Uint8Array {
  const unit = (pnus[0] ?? "").slice(0, UNIT_LENGTH);
  return writePack(
    [...pnus].sort().map((pnu) => ({
      key: pnu,
      pages: [JSON.stringify({ place_id: places[pnu] ?? placeOf(pnu), place_unit: unit })],
    })),
    { lane: "parcel-by-pnu", section: "places", unit, goldTable: "gold.parcel_panel" },
  );
}

/// Where the parcel lane's generation 1 `places` pack of `unit` sits.
export function placesKey(unit: string): string {
  return packKey({ name: "places", generation: 1 }, null, unit, PARCEL.section_packs.root);
}

/// The parcel lane's served manifest: generation 1 of each of its sections, no patches.
export function parcelManifest(): string {
  return `${JSON.stringify({
    schema_version: 2,
    unit: "parcel-by-pnu",
    base_generation: 1,
    base_object_count: 1,
    document_schema_version: "foundation-platform.parcel_by_pnu_profile.v2",
    gold_table: "gold.parcel_panel",
    gold_iceberg_snapshot_id: "999990000000000001",
    reflected_gold_iceberg_snapshot_id: "999990000000000001",
    pnu_prefix_length: 5,
    patches: [],
    object_count: 1,
    published_at_utc: "2026-01-01T00:00:00Z",
    section_packs: {
      schema_version: POLICY.manifest_section_packs_schema_version,
      format_version: POLICY.format_version,
      unit_prefix_length: POLICY.unit_prefix_length,
      document_schema_version: "foundation-platform.parcel_by_pnu_profile.v2",
      gold_table: "gold.parcel_panel",
      reflected_gold_iceberg_snapshot_id: "999990000000000001",
      document_count: 1,
      sections: PARCEL.section_packs.sections.map((name) => ({
        name,
        generation: 1,
        gold_iceberg_snapshot_id: "999990000000000001",
        document_count: 1,
        pack_count: 1,
        patch_floor: 0,
      })),
      patches: [],
    },
  })}\n`;
}

/// Puts the parcel lane's place index of `pnus` (of one dong) in `bucket`: its manifest too,
/// unless the test serves the parcel lane's own (which then lists `places`).
export async function putPlaces(
  bucket: { put(key: string, value: string | Uint8Array): Promise<unknown> },
  pnus: string[],
  withManifest = true,
): Promise<void> {
  if (withManifest) await bucket.put(PARCEL.object_key.manifest_object, parcelManifest());
  await bucket.put(placesKey((pnus[0] ?? "").slice(0, UNIT_LENGTH)), placesPack(pnus));
}
