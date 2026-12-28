import type { Edition } from "@perfectory/edge-worker/edition";
import { cacheOrigin, lanePacks, OWN, packPolicy, PNU_KEYED_FORMAT, type ServedLane } from "./lane";
import { recordsReadableDocuments } from "./schemas";

/// Section packs: one R2 object per (section, unit), head + index + body,
/// or one per part of a large unit. Each lane has one document section, `documents`,
/// keyed by place: a key is the place's birth unit, its id, then the Gold
/// row's key (its PNU, then the lane's suffix). A request names a PNU; the parcel lane's `places`
/// index, keyed by PNU, names its place and birth unit, and the document is the place's entry of
/// that PNU, else its newest code's. Packs of the format before (`PNU_KEYED_FORMAT`) are keyed by the
/// Gold row's key alone. The Worker answers with the entry's gzip member as it is
/// (`Content-Encoding: gzip`), without decompressing or parsing it. The byte layout and the
/// resolution order are the publisher's (`foundation-publisher-by-pnu/src/by_pnu_pack.rs`,
/// `.../section_packs/{read,sections}.rs`); the golden packs in `test/fixtures/section-packs/` hold
/// both sides to the same bytes.

const PREFIX_BYTES = 20;
const PNU_BYTES = 19;
/// The index section a request's PNU is looked up in.
export const PLACES_SECTION = "places";
/// Bytes after an index entry's key: offset u32, length u32, state u8.
const ENTRY_TAIL_BYTES = 9;
const STATE_DOCUMENT = 1;
const STATE_TOMBSTONE = 2;
/// The read path's bounds: how much an
/// isolate keeps, and how R2 is retried.
const readPolicy = packPolicy.read_path;
const magic = new TextEncoder().encode(packPolicy.magic);
/// Parts: a large dong is cut into packs of `{dong}-{part}` by `fnv1a32`, and its
/// part count is read from the section generation's one parts index.
const partsPolicy = packPolicy.parts;
const partedUnitPattern = new RegExp(`^(?:${partsPolicy.unit_pattern})$`);
const SHA256_PATTERN = /^[0-9a-f]{64}$/;

/// The parts index a section generation is read under: the one the manifest names by key and
/// sha256, or, for a preview (which has no manifest block), the index at its conventional key
/// when the bake wrote one.
export type PackParts =
  | { kind: "named"; key: string; sha256: string; partedUnits: number }
  | { kind: "conventional"; key: string };

export interface PackSection {
  name: string;
  generation: number;
  /// Patches up to this number are already in the generation.
  patchFloor: number;
  /// Absent for a section whose every dong is one pack.
  parts?: PackParts;
}

export interface PackPatch {
  patch: number;
  units: ReadonlySet<string>;
  /// An index section's own units (the parcel lane's `places`, packed by PNU), where they are not
  /// the documents'; empty where the patch changes nothing of it.
  indexUnits: ReadonlyMap<string, ReadonlySet<string>>;
}

/// The units `section`'s packs of `patch` are written for.
function unitsOf(patch: PackPatch, section: string): ReadonlySet<string> {
  return patch.indexUnits.get(section) ?? patch.units;
}

export interface PackPlan {
  /// What a pack's keys lead with.
  keyedBy: "place" | "pnu";
  sections: readonly PackSection[];
  /// Newest first.
  patches: readonly PackPatch[];
  unitLength: number;
  fingerprint: string;
  /// The lane the packs are of: their root and the unit their parts indexes name.
  lane: ServedLane;
  /// The `DATA_THROUGH_HEADER` of the lane's answers; empty when no source dataset has a day.
  dataThrough: string;
  /// Whether pack heads come from and go to the colo's edge cache: every published state, never
  /// a cut-over preview, whose gate measures first reads from R2
  /// (`cold_reads_not_from_r2_max_share`) and whose generation is not yet published.
  edgeHeads: boolean;
}

function isPositive(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 1;
}

function isCount(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

/// The conventional key of a section generation's parts index:
/// `{root}/{section}/g{n}/parts.json`.
export function partsKey(section: Pick<PackSection, "name" | "generation">, root = OWN.packRoot): string {
  return `${root}/${section.name}/g${section.generation}/${partsPolicy.index_file_name}`;
}

/// A section entry's `parts`: the index's key (which must be the generation's conventional one),
/// the sha256 of its bytes and the number of dongs it names; `null` when it is malformed.
function parseParts(raw: unknown, section: Pick<PackSection, "name" | "generation">, root: string): PackParts | null {
  if (typeof raw !== "object" || raw === null) return null;
  const { key, sha256, parted_units: partedUnits } = raw as Record<string, unknown>;
  if (key !== partsKey(section, root) || typeof sha256 !== "string" || !SHA256_PATTERN.test(sha256) || !isCount(partedUnits)) {
    return null;
  }
  return { kind: "named", key, sha256, partedUnits };
}

/// What the packs of a format are keyed by; `null` for a format this Worker does not read.
export function keyedByOf(format: unknown): PackPlan["keyedBy"] | null {
  if (format === packPolicy.format_version) return "place";
  return format === PNU_KEYED_FORMAT ? "pnu" : null;
}

/// Reads a manifest's `section_packs` block; `null` when it is not one this Worker can trust,
/// which the caller answers as an outage. Version 3 names no parts; version 4 is
/// the block whose sections name a parts index, and one that names none is not a version 4 block.
export function parseSectionPacks(raw: unknown, patchCeiling: number, lane: ServedLane = OWN): PackPlan | null {
  if (typeof raw !== "object" || raw === null) return null;
  const block = raw as Record<string, unknown>;
  const parted = block.schema_version === packPolicy.manifest_section_packs_parted_schema_version;
  const keyedBy = keyedByOf(block.format_version);
  if ((!parted && block.schema_version !== packPolicy.manifest_section_packs_schema_version) || keyedBy === null) {
    return null;
  }
  // A registered subject's documents are read by subject and major, whatever revision.
  if (!recordsReadableDocuments(lane.name, block)) return null;
  const unitLength = block.unit_prefix_length;
  if (!isPositive(unitLength) || unitLength > 19) return null;
  // A part unit is a dong of the contract's unit length and a part (`parts.unit_pattern`).
  if (parted && unitLength !== packPolicy.unit_prefix_length) return null;
  const names = keyedBy === "place" ? lane.sections : lane.sections.filter((name) => !lane.indexSections.includes(name));
  if (!Array.isArray(block.sections) || block.sections.length !== names.length) return null;
  const sections: PackSection[] = [];
  for (const [index, entry] of (block.sections as unknown[]).entries()) {
    if (typeof entry !== "object" || entry === null) return null;
    const { name, generation, patch_floor: patchFloor, parts: rawParts } = entry as Record<string, unknown>;
    if (typeof name !== "string" || name !== names[index] || !isPositive(generation) || !isCount(patchFloor)) {
      return null;
    }
    if (rawParts === undefined) {
      sections.push({ name, generation, patchFloor });
      continue;
    }
    if (!parted) return null;
    const parts = parseParts(rawParts, { name, generation }, lane.packRoot);
    if (parts === null) return null;
    sections.push({ name, generation, patchFloor, parts });
  }
  if (parted && sections.every((section) => section.parts === undefined)) return null;
  if (!Array.isArray(block.patches) || block.patches.length > patchCeiling) return null;
  const unitPattern = parted ? partedUnitPattern : new RegExp(`^[0-9]{${unitLength}}$`);
  const patches: PackPatch[] = [];
  for (const entry of block.patches as unknown[]) {
    if (typeof entry !== "object" || entry === null) return null;
    const { patch, units, index_units: rawIndexUnits } = entry as Record<string, unknown>;
    if (!isPositive(patch)) return null;
    const previous = patches.at(-1);
    if (previous !== undefined && previous.patch <= patch) return null;
    const unitSet = (raw: unknown): Set<string> | null =>
      Array.isArray(raw) && raw.every((unit) => typeof unit === "string" && unitPattern.test(unit))
        ? new Set(raw as string[])
        : null;
    const documentUnits = unitSet(units);
    if (documentUnits === null) return null;
    const indexUnits = new Map<string, ReadonlySet<string>>();
    if (rawIndexUnits !== undefined) {
      if (typeof rawIndexUnits !== "object" || rawIndexUnits === null || Array.isArray(rawIndexUnits)) return null;
      for (const [name, raw] of Object.entries(rawIndexUnits)) {
        const own = unitSet(raw);
        if (own === null || !lane.indexSections.includes(name)) return null;
        indexUnits.set(name, own);
      }
    }
    // A patch of numbers alone names no documents' unit, and one of documents alone no index's; of neither is none.
    if (documentUnits.size === 0 && [...indexUnits.values()].every((own) => own.size === 0)) return null;
    patches.push({ patch, units: documentUnits, indexUnits });
  }
  // Every patch by its number: the lists of two editions can end in the same patch and differ in another.
  const named = patches.length > 0 ? patches.map(({ patch }) => patch) : [Math.max(...sections.map((section) => section.patchFloor))];
  return {
    keyedBy,
    sections,
    patches,
    unitLength,
    fingerprint: `${lane.cacheScope}packs-g${sections.map((section) => section.generation).join(".")}-p${named.join(".")}`,
    lane,
    dataThrough: dataThrough(block.reflected_editions),
    edgeHeads: true,
  };
}

/// Which edition of each source dataset the answer reflects: `land_use_plan=2026-12-09`, one per
/// dataset, comma separated. A dataset that is not named has no known edition.
export const DATA_THROUGH_HEADER = "X-Data-Through";

/// A day that is not one is left out, never an outage: the documents are served all the same.
function dataThrough(editions: unknown): string {
  if (typeof editions !== "object" || editions === null) return "";
  return Object.entries(editions)
    .filter(([dataset, day]) => /^[a-z_]+$/.test(dataset) && typeof day === "string" && /^\d{4}-\d{2}-\d{2}$/.test(day))
    .map(([dataset, day]) => `${dataset}=${day}`)
    .join(", ");
}

/// Every contract section at one unpublished generation with no patches: the preview a cut-over
/// gate probes. The fingerprint names the preview's Worker version, so a fresh upload answers its
/// first reads from R2 instead of from edge copies an earlier probe left (2026-10-07: 9,952 of
/// 10,000 cold reads of gate (b) were such copies; contract `cold_reads_not_from_r2_max_share`).
/// A preview has no manifest block to name a parts index, so each section reads the one at the
/// generation's conventional key, and a generation without one is unparted.
export function previewPlan(
  generation: number,
  version: string | null,
  lane: ServedLane = OWN,
  run: string | null = null,
): PackPlan {
  return {
    keyedBy: "place",
    sections: lane.sections.map((name) => ({
      name,
      generation,
      patchFloor: 0,
      parts: { kind: "conventional", key: partsKey({ name, generation }, lane.packRoot) },
    })),
    patches: [],
    unitLength: packPolicy.unit_prefix_length,
    fingerprint: `${lane.cacheScope}${version === null ? `preview-g${generation}` : `preview-g${generation}-${version}`}${
      run === null ? "" : `-r${run}`
    }`,
    lane,
    dataThrough: "",
    edgeHeads: false,
  };
}

export interface PackHead {
  index: Uint8Array;
  entryCount: number;
  /// Bytes of every key, as the header states them.
  keyLength: number;
  bodyStart: number;
  bodyLength: number;
  /// The pack's R2 `etag`, unquoted: what every later read of the same key must return.
  etag: string;
  /// The dong, or its part, the pack was written for.
  unit: string;
  /// The header's pages table: each paged key's page member lengths, the first
  /// the entry's own. Empty for a pack whose every document is whole.
  pages: ReadonlyMap<string, readonly number[]>;
  /// The header's superseded table: each key whose PNU is no longer its
  /// place's newest code, with the day that code ended. Empty where every key is the newest.
  superseded: ReadonlyMap<string, string>;
}

/// What one pack read leaves behind: its head (every pack is read by head, then
/// the one document by range, whatever its size).
export interface PackCopy {
  head: PackHead;
}

/// One request's reads: what the read path did, in the words `Server-Timing` and the structured
/// logs use. Wall time in a Worker advances only across I/O, so the milliseconds here are time
/// spent waiting on R2.
export class ReadTrace {
  r2Gets = 0;
  retries = 0;
  /// Per section: `{memory|edge|r2}-{head|absent}`, and `+range` for the document's R2 read;
  /// `edge-answer` when the PNU's answer came from its edge copy.
  readonly sections = new Map<string, string>();
  /// Per section: milliseconds waiting on R2, every attempt included.
  readonly sectionR2Ms = new Map<string, number>();
  readonly failures: string[] = [];
  /// The parts index reads, apart from the pack reads above: an isolate reads a
  /// section's index once, so they are not part of what a first read of a PNU costs.
  partsGets = 0;
  /// Per section: where its parts index came from, `r2`, `memory` or `absent` (a preview's
  /// generation without one).
  readonly parts = new Map<string, string>();
  /// Per section: milliseconds waiting on R2 for its parts index.
  readonly partsR2Ms = new Map<string, number>();
  /// The lane manifest's R2 reads, apart from the pack reads: it is read once a minute per
  /// location (edge copy), not once per PNU.
  manifestGets = 0;
  manifestR2Ms = 0;

  note(section: string, label: string): void {
    const previous = this.sections.get(section);
    this.sections.set(section, previous === undefined ? label : `${previous}+${label}`);
  }

  /// One R2 attempt of `section` from `started` to `ended` (`Date.now()`). A section's heads are read at
  /// once (findDocument), so its time is the wall time some read of it was waiting, not their sum.
  waited(section: string, started: number, ended: number): void {
    const spans = this.spans.get(section) ?? [];
    spans.push([started, ended]);
    this.spans.set(section, spans);
    this.sectionR2Ms.set(section, coveredMs(spans));
  }

  private readonly spans = new Map<string, Array<[number, number]>>();

  /// The R2 wait on the request's critical path: sections are read at once, so the longest.
  get r2Ms(): number {
    return Math.max(0, ...this.sectionR2Ms.values());
  }
}

/// How long at least one of `spans` was open.
function coveredMs(spans: ReadonlyArray<readonly [number, number]>): number {
  let covered = 0;
  let reach = Number.NEGATIVE_INFINITY;
  for (const [start, end] of [...spans].sort((a, b) => a[0] - b[0])) {
    if (end <= reach) continue;
    covered += end - Math.max(start, reach);
    reach = end;
  }
  return covered;
}

/// The policy a read runs under and what it may wait on. `sleep` and `random` are the clock and
/// the jitter, injectable so a test can plant transient errors without real delays.
export interface PackReads {
  bucket: Pick<R2Bucket, "get">;
  ctx: ExecutionContext;
  /// The edition the request answers from, to its end; `null` where there is none yet.
  edition: Edition | null;
  trace: ReadTrace;
  /// `Date.now()` past which no further R2 attempt starts.
  deadline: number;
  sleep?: (ms: number) => Promise<void>;
  random?: () => number;
}

/// Starts the reads of one request under the contract's R2 deadline.
export function packReads(bucket: Pick<R2Bucket, "get">, ctx: ExecutionContext): PackReads {
  return { bucket, ctx, edition: null, trace: new ReadTrace(), deadline: Date.now() + readPolicy.r2_deadline_ms };
}

/// Packs this isolate holds, least recently used first, within a byte budget: a pack key is
/// create-only, so a copy is never stale (Haystack: the metadata a read needs stays in memory).
const packMemory = new Map<string, PackCopy>();
let packMemoryBytes = 0;

function copyBytes(copy: PackCopy): number {
  return copy.head.index.byteLength;
}

/// Forgets every pack and parts index this isolate remembers (tests, to stand for a new isolate).
export function forgetPacks(): void {
  packMemory.clear();
  packMemoryBytes = 0;
  partsMemory.clear();
}

function remember(key: string, copy: PackCopy): void {
  const previous = packMemory.get(key);
  if (previous !== undefined) {
    packMemory.delete(key);
    packMemoryBytes -= copyBytes(previous);
  }
  const size = copyBytes(copy);
  if (size > readPolicy.memory_budget_bytes) return;
  packMemory.set(key, copy);
  packMemoryBytes += size;
  for (const [oldest, held] of packMemory) {
    if (packMemoryBytes <= readPolicy.memory_budget_bytes) break;
    packMemory.delete(oldest);
    packMemoryBytes -= copyBytes(held);
  }
}

function recall(key: string): PackCopy | undefined {
  const copy = packMemory.get(key);
  if (copy !== undefined) {
    packMemory.delete(key);
    packMemory.set(key, copy);
  }
  return copy;
}

/// The pack is not what its key and the contract say: never retried, always an outage.
export class PackFormatError extends Error {}

/// R2 did not answer within the read policy (attempts or deadline spent): the only 503 that is
/// not an inconsistency, and only after the bounded retries.
export class PackReadUnavailable extends Error {}

/// Parses the head; `null` when `bytes` stop before it ends (then the caller reads further).
export function parseHead(bytes: Uint8Array, etag: string): PackHead | null {
  if (bytes.length < PREFIX_BYTES) throw new PackFormatError("short pack");
  for (let i = 0; i < magic.length; i += 1) {
    if (bytes[i] !== magic[i]) throw new PackFormatError("not a section pack");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const version = view.getUint16(8, true);
  if ((version !== packPolicy.format_version && version !== PNU_KEYED_FORMAT) || view.getUint16(10, true) !== 0) {
    throw new PackFormatError("unknown pack format");
  }
  const headerLength = view.getUint32(12, true);
  const indexLength = view.getUint32(16, true);
  const headLength = PREFIX_BYTES + headerLength + indexLength;
  if (bytes.length < headLength) return null;
  const header = JSON.parse(
    new TextDecoder().decode(bytes.subarray(PREFIX_BYTES, PREFIX_BYTES + headerLength)),
  ) as Record<string, unknown>;
  // Every pack states its key length, as the publisher reads it, but one whose keys are PNUs by its format.
  const keyLength = version === PNU_KEYED_FORMAT ? PNU_BYTES : keyLengthOf(header);
  const entryBytes = keyLength + ENTRY_TAIL_BYTES;
  if (indexLength % entryBytes !== 0) throw new PackFormatError("torn index");
  const entryCount = indexLength / entryBytes;
  if (
    header.format_version !== version ||
    header.compression !== "gzip" ||
    header.entry_count !== entryCount ||
    !isCount(header.body_length)
  ) {
    throw new PackFormatError("pack header disagrees with its index");
  }
  return {
    // A view, not a copy: the caller decides which bytes behind it are kept.
    index: bytes.subarray(PREFIX_BYTES + headerLength, headLength),
    entryCount,
    keyLength,
    bodyStart: headLength,
    bodyLength: header.body_length,
    etag,
    unit: String(header.unit),
    pages: pagesOf(header.pages),
    superseded: supersededOf(header.superseded),
  };
}

const DAY_PATTERN = /^[0-9]{4}-[0-9]{2}-[0-9]{2}$/;

/// The header's superseded table, held to the shape the publisher writes: a day by key.
function supersededOf(raw: unknown): ReadonlyMap<string, string> {
  if (raw === undefined) return new Map();
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) throw new PackFormatError("superseded table is not an object");
  const superseded = new Map<string, string>();
  for (const [key, day] of Object.entries(raw)) {
    if (typeof day !== "string" || !DAY_PATTERN.test(day)) throw new PackFormatError("superseded table names no day");
    superseded.set(key, day);
  }
  return superseded;
}

const pagesPolicy = readPolicy.request_cpu_budget.pages;

/// The header's pages table, held to the shape the publisher writes: 2 to
/// `max_pages` member lengths a key, each within what one request may copy. Where the members sit
/// is checked against the entry when one is read.
function pagesOf(raw: unknown): ReadonlyMap<string, readonly number[]> {
  if (raw === undefined) return new Map();
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) throw new PackFormatError("pages table is not an object");
  const pages = new Map<string, readonly number[]>();
  for (const [key, lengths] of Object.entries(raw)) {
    if (
      !Array.isArray(lengths) ||
      lengths.length < 2 ||
      lengths.length > pagesPolicy.max_pages ||
      !lengths.every((length) => Number.isInteger(length) && length > 0 && length <= readPolicy.request_cpu_budget.document_max_bytes)
    ) {
      throw new PackFormatError("pages table names no pages");
    }
    pages.set(key, lengths as number[]);
  }
  return pages;
}

function keyLengthOf(header: Record<string, unknown>): number {
  const length = header.key_length;
  if (typeof length !== "number" || !Number.isInteger(length) || length < 1 || length > packPolicy.max_key_bytes) {
    throw new PackFormatError("the pack states no key length");
  }
  return length;
}

/// The length of a pack's head (prefix, header JSON and index) from its first 20 bytes.
function headLength(prefix: Uint8Array): number {
  for (let i = 0; i < magic.length; i += 1) {
    if (prefix[i] !== magic[i]) throw new PackFormatError("not a section pack");
  }
  const view = new DataView(prefix.buffer, prefix.byteOffset, prefix.byteLength);
  return PREFIX_BYTES + view.getUint32(12, true) + view.getUint32(16, true);
}

class AttemptTimeout extends Error {}

/// Why an R2 attempt failed, in the words the logs use: `timeout`, or R2's five-digit error code.
function failureClass(error: unknown): string {
  if (error instanceof AttemptTimeout) return "timeout";
  const message = error instanceof Error ? error.message : String(error);
  const code = message.match(/\((\d{5})\)/)?.[1];
  return code === undefined ? `r2:${message.slice(0, 80)}` : `r2:${code}`;
}

function within<T>(work: Promise<T>, milliseconds: number): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new AttemptTimeout("R2 attempt ran past the read deadline")), milliseconds);
  });
  return Promise.race([work, timeout]).finally(() => clearTimeout(timer));
}

/// One R2 read with its body, retried while it fails transiently: at most `r2_attempts` attempts,
/// each bounded by `r2_attempt_timeout_ms` and by what is left of the request's deadline, with
/// full-jitter backoff between them (AWS Architecture Blog, "Exponential Backoff And Jitter"). An
/// attempt that stalls is abandoned at its own bound and asked again, so one stalled read cannot
/// spend the whole deadline (the Tail at Scale: a retry of a slow request usually lands on a fast
/// path). A pack that is not what it should be (`PackFormatError`) is never retried: retrying cannot
/// make it right.
export async function withRetry<T>(
  reads: PackReads,
  what: { section: string; key: string; phase: "pack" | "range" | "parts" | "manifest" },
  attempt: () => Promise<T>,
): Promise<T> {
  const sleep = reads.sleep ?? ((ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)));
  const random = reads.random ?? Math.random;
  const parts = what.phase === "parts";
  const manifest = what.phase === "manifest";
  let lastClass = "deadline";
  for (let tried = 0; tried < readPolicy.r2_attempts; tried += 1) {
    const left = reads.deadline - Date.now();
    if (left <= 0) break;
    const started = Date.now();
    if (parts) reads.trace.partsGets += 1;
    else if (manifest) reads.trace.manifestGets += 1;
    else reads.trace.r2Gets += 1;
    try {
      return await within(attempt(), Math.min(left, readPolicy.r2_attempt_timeout_ms));
    } catch (error) {
      if (error instanceof PackFormatError) throw error;
      lastClass = failureClass(error);
      reads.trace.failures.push(`${what.section}:${what.phase}:${lastClass}`);
      console.log(
        JSON.stringify({
          event: "pack_read_retry",
          section: what.section,
          key: what.key,
          phase: what.phase,
          attempt: tried + 1,
          error_class: lastClass,
          elapsed_ms: Date.now() - started,
        }),
      );
    } finally {
      const waited = Date.now() - started;
      if (parts) {
        reads.trace.partsR2Ms.set(what.section, (reads.trace.partsR2Ms.get(what.section) ?? 0) + waited);
      } else if (manifest) {
        reads.trace.manifestR2Ms += waited;
      } else {
        reads.trace.waited(what.section, started, started + waited);
      }
    }
    if (tried + 1 < readPolicy.r2_attempts) {
      const backoff = random() * readPolicy.r2_retry_base_ms * 2 ** tried;
      if (Date.now() + backoff >= reads.deadline) break;
      reads.trace.retries += 1;
      await sleep(backoff);
    }
  }
  throw new PackReadUnavailable(`${what.section} ${what.phase}: R2 unavailable (${lastClass})`);
}

/// One pack's head: isolate memory, then the colo's edge cache, then R2 (one read rule). The head comes from one
/// ranged GET of the pack's first `HEAD_READ_BYTES`, handed over by the runtime as one buffer, and a
/// head longer than that from one more ranged GET of the rest. On 2026-10-14 the head streamed in
/// chunks a JavaScript loop copied cost CPU in step with its size (heads of 200-500 KB: p90 10 ms,
/// p99 up to 23 ms); one ranged read measured p90 4 ms whatever the size, at the same latency.
/// `null` when the pack does not exist.
///
/// The head's bytes also go to the edge cache (Cache API), which every isolate of the colo shares:
/// isolate memory alone left each new isolate to read a head R2 had already served, and on the
/// 2026-12-11 cold load test the panel's Worker time was that first R2 read (edge p95 1.0 s). The
/// copy is the head's bytes under the pack key, which names its section generation and is
/// create-only, so it is never stale and the parse is this version's; an absent pack is not copied.
export async function readPack(reads: PackReads, section: string, key: string, edgeHeads: boolean): Promise<PackCopy | null> {
  const remembered = recall(key);
  if (remembered !== undefined) {
    reads.trace.note(section, "memory-head");
    return remembered;
  }
  const shared = edgeHeads ? await headFromEdge(key) : null;
  if (shared !== null) {
    remember(key, shared);
    reads.trace.note(section, "edge-head");
    return shared;
  }
  const head = await withRetry(reads, { section, key, phase: "pack" }, () => fetchHead(reads.bucket, key));
  if (head === null) {
    reads.trace.note(section, "r2-absent");
    return null;
  }
  const copy = { head: parsedHead(head.bytes, head.etag) };
  remember(key, copy);
  if (edgeHeads) reads.ctx.waitUntil(caches.default.put(headCacheUrl(key), headCacheResponse(head)));
  reads.trace.note(section, "r2-head");
  return copy;
}

const headCacheOrigin = `${cacheOrigin}/pack-head/`;
const HEAD_ETAG_HEADER = "X-Pack-Etag";

/// The edge cache identity of a pack's head: the pack key itself, under the Worker's synthetic
/// origin, so no client URL can name or shape it.
export function headCacheUrl(key: string): string {
  return `${headCacheOrigin}${key}`;
}

function headCacheResponse(head: HeadBytes): Response {
  // A copy: the parsed head keeps views into these bytes, and a body must not share them.
  return new Response(head.bytes.slice(), {
    headers: { "Cache-Control": packPolicy.cache_control, [HEAD_ETAG_HEADER]: head.etag },
  });
}

/// A pack's head from the edge cache, or `null` when the colo holds none (or it carries no tag).
async function headFromEdge(key: string): Promise<PackCopy | null> {
  const cached = await caches.default.match(headCacheUrl(key));
  if (cached === undefined) return null;
  const etag = cached.headers.get(HEAD_ETAG_HEADER);
  if (etag === null || etag === "") return null;
  return { head: parsedHead(new Uint8Array(await cached.arrayBuffer()), etag) };
}

/// A pack's head bytes as R2 served them, and the entity tag every later read must match.
interface HeadBytes {
  bytes: Uint8Array;
  etag: string;
}

function parsedHead(bytes: Uint8Array, etag: string): PackHead {
  const parsed = parseHead(bytes, etag);
  if (parsed === null) throw new PackFormatError("pack head is shorter than declared");
  return parsed;
}

/// The bytes the first head read asks for: the head of 97% of the served packs ends within them
/// (2026-10-14 sample). A `Range` header, not an offset and length, so a pack shorter than this is
/// served whole as HTTP ranges are.
const HEAD_READ_BYTES = 262144;

async function fetchHead(bucket: Pick<R2Bucket, "get">, key: string): Promise<HeadBytes | null> {
  const object = await bucket.get(key, { range: new Headers({ Range: `bytes=0-${HEAD_READ_BYTES - 1}` }) });
  if (object === null) return null;
  if (!("body" in object)) throw new PackFormatError("pack read returned no body");
  const first = new Uint8Array(await object.arrayBuffer());
  if (first.byteLength < PREFIX_BYTES) throw new PackFormatError("short pack");
  const wanted = headLength(first);
  if (wanted > object.size) throw new PackFormatError("pack head is shorter than declared");
  if (wanted <= first.byteLength) return { bytes: first.slice(0, wanted), etag: object.etag };
  const rest = await bucket.get(key, { range: { offset: first.byteLength, length: wanted - first.byteLength } });
  if (rest === null || !("body" in rest) || rest.etag !== object.etag) {
    // Pack keys are create-only: never join one version's head to another's.
    throw new PackFormatError("pack changed or vanished under its head read");
  }
  const head = new Uint8Array(wanted);
  head.set(first);
  head.set(new Uint8Array(await rest.arrayBuffer()), first.byteLength);
  return { bytes: head, etag: object.etag };
}

/// FNV-1a, 32 bit, over the ASCII bytes of `text` (the contract's `parts.hash_definition`): the
/// hash that places a PNU in its dong's part. The publisher's twin is `r2_layout::by_pnu_packs`;
/// both are held to the contract's `parts.hash_test_vectors`.
export function fnv1a32(text: string): number {
  let hash = 0x811c9dc5;
  for (const byte of new TextEncoder().encode(text)) {
    hash = Math.imul(hash ^ byte, 0x01000193);
  }
  return hash >>> 0;
}

/// The part counts of one section generation: the dongs of more than one part, by dong.
export type PartCounts = ReadonlyMap<string, number>;

const NO_PARTS: PartCounts = new Map();
/// Parts indexes this isolate holds, least recently used first, by identity (`sha256:<hex>` for a
/// manifest-named index, `key:<key>` for a preview's): an index is immutable, and a lane reads one
/// generation per section (two across a publish), so a handful is enough.
const PARTS_MEMORY_ENTRIES = 4;
const partsMemory = new Map<string, PartCounts>();

function rememberParts(identity: string, counts: PartCounts): void {
  partsMemory.delete(identity);
  partsMemory.set(identity, counts);
  for (const oldest of partsMemory.keys()) {
    if (partsMemory.size <= PARTS_MEMORY_ENTRIES) break;
    partsMemory.delete(oldest);
  }
}

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return [...digest].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/// A parts index's bytes, checked against the section generation it is read for: the contract's
/// index schema, this lane's unit, the section and generation, the contract's hash, and every
/// entry a dong of the unit length with a count of at least 2 whose last part is still a unit the
/// contract allows. A manifest-named index must also name exactly as many dongs as the manifest says.
function parsePartsIndex(bytes: Uint8Array, section: PackSection, partedUnits: number | null, unit: string): PartCounts {
  let raw: unknown;
  try {
    raw = JSON.parse(new TextDecoder("utf-8", { fatal: true, ignoreBOM: false }).decode(bytes));
  } catch {
    throw new PackFormatError("parts index is not JSON");
  }
  if (typeof raw !== "object" || raw === null) throw new PackFormatError("parts index is not an object");
  const index = raw as Record<string, unknown>;
  if (
    index.schema_version !== partsPolicy.index_schema_version ||
    index.unit !== unit ||
    index.section !== section.name ||
    index.generation !== section.generation ||
    index.hash !== partsPolicy.hash ||
    typeof index.parts !== "object" ||
    index.parts === null ||
    Array.isArray(index.parts)
  ) {
    throw new PackFormatError("parts index is not this section generation's");
  }
  const dongPattern = new RegExp(`^[0-9]{${packPolicy.unit_prefix_length}}$`);
  const counts = new Map<string, number>();
  for (const [dong, count] of Object.entries(index.parts as Record<string, unknown>)) {
    if (
      !dongPattern.test(dong) ||
      typeof count !== "number" ||
      !Number.isSafeInteger(count) ||
      count < 2 ||
      !partedUnitPattern.test(`${dong}-${count - 1}`)
    ) {
      throw new PackFormatError("parts index entry is not a dong of more than one part");
    }
    counts.set(dong, count);
  }
  if (partedUnits !== null && counts.size !== partedUnits) {
    throw new PackFormatError("parts index names another number of dongs than the manifest");
  }
  return counts;
}

/// The part counts a section generation is read under: none for an unparted section; else its
/// index from isolate memory, or read once from R2. A manifest-named index that is missing, or
/// whose bytes do not hash to the manifest's sha256, is an outage, never a guess; a preview's
/// conventional index that is absent leaves the generation unparted.
async function partCounts(reads: PackReads, section: PackSection, unit: string): Promise<PartCounts> {
  const parts = section.parts;
  if (parts === undefined) return NO_PARTS;
  const identity = parts.kind === "named" ? `sha256:${parts.sha256}` : `key:${parts.key}`;
  const remembered = partsMemory.get(identity);
  if (remembered !== undefined) {
    rememberParts(identity, remembered);
    reads.trace.parts.set(section.name, "memory");
    return remembered;
  }
  const bytes = await withRetry(reads, { section: section.name, key: parts.key, phase: "parts" }, async () => {
    const object = await reads.bucket.get(parts.key);
    if (object === null) return null;
    if (!("body" in object)) throw new PackFormatError("parts index read returned no body");
    return new Uint8Array(await object.arrayBuffer());
  });
  let counts: PartCounts;
  if (bytes === null) {
    if (parts.kind === "named") throw new PackFormatError(`listed parts index ${parts.key} is missing`);
    reads.trace.parts.set(section.name, "absent");
    counts = NO_PARTS;
  } else {
    if (parts.kind === "named" && (await sha256Hex(bytes)) !== parts.sha256) {
      throw new PackFormatError(`parts index ${parts.key} does not hash to the manifest's sha256`);
    }
    counts = parsePartsIndex(bytes, section, parts.kind === "named" ? parts.partedUnits : null, unit);
    reads.trace.parts.set(section.name, "r2");
  }
  rememberParts(identity, counts);
  return counts;
}

/// The pack key of a place's document (the publisher's `by_pnu_packs::place_key`).
export function placeKey(unit: string, place: string, goldKey: string): string {
  return `${unit}${place}${goldKey}`;
}

/// The unit of `key`: the unit it leads with, or `{unit}-{fnv1a32(anchor) mod K}` when the
/// generation's index gives the unit K > 1 parts. A document's anchor is its place, so a place's
/// keys share one part; a key that names no place is its own.
export function partUnit(counts: PartCounts, unitLength: number, key: string, anchor = key): string {
  const dong = key.slice(0, unitLength);
  const count = counts.get(dong) ?? 1;
  return count === 1 ? dong : `${dong}-${fnv1a32(anchor) % count}`;
}

interface Entry {
  state: typeof STATE_DOCUMENT | typeof STATE_TOMBSTONE;
  offset: number;
  length: number;
}

function compareKey(index: Uint8Array, at: number, key: Uint8Array, keyLength: number): number {
  for (let i = 0; i < keyLength; i += 1) {
    const difference = (index[at + i] ?? 0) - (key[i] ?? 0);
    if (difference !== 0) return difference;
  }
  return 0;
}

/// Binary search over the sorted index for `key`: a PNU, or a PNU and its lane's suffix. A
/// key of another length than the pack's is in no entry.
export function findEntry(head: PackHead, key: string): Entry | null {
  const target = new TextEncoder().encode(key);
  if (target.length !== head.keyLength) return null;
  const entryBytes = head.keyLength + ENTRY_TAIL_BYTES;
  const view = new DataView(head.index.buffer, head.index.byteOffset, head.index.byteLength);
  let low = 0;
  let high = head.entryCount - 1;
  while (low <= high) {
    const middle = (low + high) >>> 1;
    const at = middle * entryBytes;
    const order = compareKey(head.index, at, target, head.keyLength);
    if (order === 0) {
      const tail = at + head.keyLength;
      const state = head.index[tail + 8];
      if (state !== STATE_DOCUMENT && state !== STATE_TOMBSTONE) {
        throw new PackFormatError("unknown entry state");
      }
      const entry = { state, offset: view.getUint32(tail, true), length: view.getUint32(tail + 4, true) } as Entry;
      if (entry.offset + entry.length > head.bodyLength) throw new PackFormatError("entry past the body");
      return entry;
    }
    if (order < 0) low = middle + 1;
    else high = middle - 1;
  }
  return null;
}

/// A served document: its gzip member as the pack holds it, and a strong entity tag. A pack key is
/// create-only, so the pack's own tag and the member's place in it name these bytes exactly.
export interface ServedDocument {
  member: Uint8Array;
  etag: string;
}

/// One document's gzip member, by one range read whose entity tag must be the head's. The tag is compared on the answer rather than sent as
/// `onlyIf.etagMatches`: a pack key is create-only, so the condition never decides anything, and
/// it cost CPU on every large-pack read (2026-10-06, 590 reads: p99 8.4 ms with it, 6.7 ms
/// without). A rewritten key would still be refused here, only after its bytes arrived.
async function readDocument(
  reads: PackReads,
  section: string,
  key: string,
  copy: PackCopy,
  entry: Entry,
): Promise<ServedDocument> {
  const start = copy.head.bodyStart + entry.offset;
  const etag = `${copy.head.etag}-${entry.offset}`;
  reads.trace.note(section, "range");
  const member = await withRetry(reads, { section, key, phase: "range" }, async () => {
    const object = await reads.bucket.get(key, { range: { offset: start, length: entry.length } });
    if (object === null || !("body" in object) || object.etag !== copy.head.etag) {
      // Pack keys are create-only: never combine a remembered head with other bytes.
      throw new PackFormatError("pack changed or vanished under its remembered head");
    }
    return new Uint8Array(await object.arrayBuffer());
  });
  return { member, etag };
}

const answerCacheOrigin = `${cacheOrigin}/answer/`;
const ANSWER_ETAG_HEADER = "X-Member-Etag";

/// The edge cache identity of one PNU's served member under one served state: the plan's
/// fingerprint names the generations and patches, so a new publish never answers from a copy of
/// the previous one, and the synthetic origin keeps any client URL from naming or shaping it.
/// Page 1 keeps the PNU's own identity; page `n` of a paged document is `<pnu>/<n>`.
export function answerCacheUrl(fingerprint: string, pnu: string, page = 1): string {
  return `${answerCacheOrigin}${encodeURIComponent(fingerprint)}/${pnu}${page === 1 ? "" : `/${page}`}`;
}

/// The edge copy of a served member: its bytes as the pack holds them, its entity tag beside them.
/// Stored without `Content-Encoding`, so the Cache API keeps the bytes as they are.
export function answerCacheResponse(document: ServedDocument): Response {
  return new Response(document.member, {
    headers: { "Cache-Control": packPolicy.cache_control, [ANSWER_ETAG_HEADER]: document.etag },
  });
}

/// A PNU's served member from the edge cache, or `null` when there is none (or it carries no tag).
/// A warm read of the same PNU is then one cache lookup, as on the object path, with no pack read.
export async function answerFromCache(fingerprint: string, pnu: string, page = 1): Promise<ServedDocument | null> {
  const cached = await caches.default.match(answerCacheUrl(fingerprint, pnu, page));
  if (cached === undefined) return null;
  const etag = cached.headers.get(ANSWER_ETAG_HEADER);
  const member = new Uint8Array(await cached.arrayBuffer());
  return etag === null || etag === "" || member.byteLength === 0 ? null : { member, etag };
}

export type Resolved =
  | ({ kind: "document" } & ServedDocument)
  | { kind: "tombstone" }
  | { kind: "absent" };

export function packKey(
  section: Pick<PackSection, "name" | "generation">,
  patch: number | null,
  unit: string,
  root = OWN.packRoot,
): string {
  const patchDir = patch === null ? "" : `p${patch}/`;
  return `${root}/${section.name}/g${section.generation}/${patchDir}${unit}${packPolicy.suffix}`;
}

/// Page `page` of a document's entry: page 1 is the entry itself; a later page
/// follows it in the body by the pack's pages table. `null` when the document has no such page.
function pageEntry(head: PackHead, key: string, entry: Entry, page: number): Entry | null {
  if (page === 1) return entry;
  const lengths = head.pages.get(key);
  if (lengths === undefined || page > lengths.length) return null;
  if (lengths[0] !== entry.length) throw new PackFormatError("pages table disagrees with its entry");
  let offset = entry.offset;
  for (let i = 0; i < page - 1; i += 1) offset += lengths[i] ?? 0;
  const length = lengths[page - 1] ?? 0;
  if (offset + length > head.bodyLength) throw new PackFormatError("page past the body");
  return { state: entry.state, offset, length };
}

/// The dong of a pack unit: `9999900001`, or `9999900001-0007` for a part of it.
const dongOf = (unit: string) => unit.split("-", 1)[0];

/// Every entry of the sorted index whose key starts with `prefix`: a place's keys sit side by
/// side (its unit and id lead them).
function entriesWithPrefix(head: PackHead, prefix: string): Array<[string, Entry]> {
  const target = new TextEncoder().encode(prefix);
  const entryBytes = head.keyLength + ENTRY_TAIL_BYTES;
  const view = new DataView(head.index.buffer, head.index.byteOffset, head.index.byteLength);
  const decoder = new TextDecoder();
  let low = 0;
  let high = head.entryCount;
  while (low < high) {
    const middle = (low + high) >>> 1;
    if (compareKey(head.index, middle * entryBytes, target, target.length) < 0) low = middle + 1;
    else high = middle;
  }
  const found: Array<[string, Entry]> = [];
  for (let at = low; at < head.entryCount; at += 1) {
    const start = at * entryBytes;
    if (compareKey(head.index, start, target, target.length) !== 0) break;
    const tail = start + head.keyLength;
    const state = head.index[tail + 8];
    if (state !== STATE_DOCUMENT && state !== STATE_TOMBSTONE) throw new PackFormatError("unknown entry state");
    const entry = { state, offset: view.getUint32(tail, true), length: view.getUint32(tail + 4, true) } as Entry;
    if (entry.offset + entry.length > head.bodyLength) throw new PackFormatError("entry past the body");
    found.push([decoder.decode(head.index.subarray(start, tail)), entry]);
  }
  return found;
}

/// Where a document is looked for: its exact key, and, in packs keyed by place, the place whose keys
/// of the same suffix are looked at when it holds no entry of that key: the newest code's answers.
interface Lookup {
  key: string;
  place?: Place & { suffix: string };
}

/// The newest code of a place among candidates: a key not superseded, else the latest day its
/// code ended; the greater key breaks a tie.
function newer(candidate: { key: string; until: string | null }, best: { key: string; until: string | null } | null): boolean {
  if (best === null) return true;
  if ((candidate.until === null) !== (best.until === null)) return candidate.until === null;
  if (candidate.until !== null && best.until !== null && candidate.until !== best.until) return candidate.until > best.until;
  return candidate.key > best.key;
}

/// The document of a key in one section: the newest patch naming its unit and holding it, else the
/// base. A patch the manifest lists but R2 lacks is an outage, not an absence. The base and the
/// patches of a parted generation share its parts, so a patch naming a parted
/// dong by its bare dong was written under other part counts: an outage too. Every page of a paged
/// document comes from the pack that holds its entry, so pages of two bakes never mix.
///
/// Every pack the answer may come from (each patch naming the unit, and the base) is read at once,
/// then searched newest first: a cold read waits for one round of head reads and its range, not one
/// round per patch. On 2026-12-11 a cold parcel read walked three patches and the base one after
/// another (`r2-head+r2-head+r2-head+r2-head+range`, 141-1,593 ms of R2 waiting, W139b), which put the
/// load test's cold panel p95 at 1.7 s. A read the walk never reaches decides nothing, as before: its
/// failure is not the answer's.
async function findDocument(reads: PackReads, plan: PackPlan, section: PackSection, lookup: Lookup, page: number): Promise<Resolved> {
  const { key } = lookup;
  const unit = partUnit(await partCounts(reads, section, plan.lane.unit), plan.unitLength, key, lookup.place?.place);
  const dong = key.slice(0, plan.unitLength);
  const patchKeys: string[] = [];
  for (const patch of plan.patches) {
    if (patch.patch <= section.patchFloor) continue;
    const units = unitsOf(patch, section.name);
    if (unit !== dong && units.has(dong)) {
      throw new PackFormatError(`patch p${patch.patch} names parted dong ${dong} unparted`);
    }
    if (units.has(unit)) patchKeys.push(packKey(section, patch.patch, unit, plan.lane.packRoot));
  }
  const baseKey = packKey(section, null, unit, plan.lane.packRoot);
  const packKeys = [...patchKeys, baseKey];
  const copies = await Promise.allSettled(packKeys.map((at) => readPack(reads, section.name, at, plan.edgeHeads)));
  const copyOf = (at: number): PackCopy | null => {
    const read = copies[at];
    if (read === undefined) throw new PackFormatError("a pack read went missing");
    if (read.status === "rejected") throw read.reason;
    let copy = read.value;
    if (copy !== null && dongOf(copy.head.unit) !== dong) {
      // Another dong's documents under this one's name: nobody's answer here, and told.
      console.log(JSON.stringify({ event: "pack_of_another_dong", unit, holds: copy.head.unit }));
      copy = null;
    }
    if (copy === null && at < patchKeys.length) throw new PackFormatError(`listed patch pack ${packKeys[at]} is missing`);
    return copy;
  };
  const answer = async (at: number, copy: PackCopy, entryKey: string, entry: Entry): Promise<Resolved> => {
    const paged = pageEntry(copy.head, entryKey, entry, page);
    if (paged === null) return { kind: "absent" };
    return { kind: "document", ...(await readDocument(reads, section.name, packKeys[at] ?? baseKey, copy, paged)) };
  };
  for (let at = 0; at < packKeys.length; at += 1) {
    const copy = copyOf(at);
    if (copy === null) break;
    const entry = findEntry(copy.head, key);
    if (entry === null) continue;
    if (entry.state === STATE_TOMBSTONE) {
      if (at === patchKeys.length) throw new PackFormatError("tombstone in a base pack");
      return { kind: "tombstone" };
    }
    return answer(at, copy, key, entry);
  }
  const place = lookup.place;
  if (place === undefined) return { kind: "absent" };
  // The place holds no entry of the requested code: its newest code's, newest layer first.
  const seen = new Set<string>();
  let best: { key: string; until: string | null; at: number; copy: PackCopy; entry: Entry } | null = null;
  for (let at = 0; at < packKeys.length; at += 1) {
    const copy = copyOf(at);
    if (copy === null) break;
    for (const [candidate, entry] of entriesWithPrefix(copy.head, `${place.unit}${place.place}`)) {
      if (candidate.length !== key.length || !candidate.endsWith(place.suffix) || seen.has(candidate)) continue;
      seen.add(candidate);
      if (entry.state === STATE_TOMBSTONE) continue;
      const found = { key: candidate, until: copy.head.superseded.get(candidate) ?? null, at, copy, entry };
      if (newer(found, best)) best = found;
    }
  }
  if (best === null) return { kind: "absent" };
  return answer(best.at, best.copy, best.key, best.entry);
}

/// Where a PNU's place is, by the parcel lane's `places` index.
export interface Place {
  place: string;
  unit: string;
}

const PLACE_ID_PATTERN = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

/// The place `places` (a plan of the parcel lane) names for `pnu`; `null` when no live entry
/// names it, which the request answers as not found.
export async function findPlace(reads: PackReads, places: PackPlan, pnu: string): Promise<Place | null> {
  const section = places.sections.find((candidate) => candidate.name === PLACES_SECTION);
  if (section === undefined) throw new PackFormatError(`the ${places.lane.name} packs hold no ${PLACES_SECTION} index`);
  const found = await findDocument(reads, places, section, { key: pnu }, 1);
  if (found.kind !== "document") return null;
  const text = await new Response(new Blob([found.member]).stream().pipeThrough(new DecompressionStream("gzip"))).text();
  let entry: unknown;
  try {
    entry = JSON.parse(text);
  } catch {
    throw new PackFormatError(`the ${PLACES_SECTION} entry of ${pnu} is not JSON`);
  }
  const { place_id: place, place_unit: unit } = (entry ?? {}) as Record<string, unknown>;
  if (
    typeof place !== "string" ||
    !PLACE_ID_PATTERN.test(place) ||
    typeof unit !== "string" ||
    unit.length !== places.unitLength ||
    !/^[0-9]+$/.test(unit)
  ) {
    throw new PackFormatError(`the ${PLACES_SECTION} entry of ${pnu} names no place`);
  }
  return { place, unit };
}

/// The answer to a request for `goldKey` (a PNU, then the lane's suffix) from the lane's document
/// section (the contract's anchor): the place `places` names for its PNU, then that place's document
/// of the key, else of its newest code; the key's own document where the packs are keyed by PNU
/// (`places` is `null`). Page `page`, 1 unless the request names a later page.
export async function resolvePacks(
  reads: PackReads,
  plan: PackPlan,
  places: PackPlan | null,
  goldKey: string,
  page = 1,
): Promise<Resolved> {
  const documents = plan.sections.filter((section) => !plan.lane.indexSections.includes(section.name));
  const [section, ...others] = documents;
  if (section === undefined || others.length > 0 || section.name !== lanePacks.anchor_section) {
    throw new PackFormatError("a plan serves exactly the contract's one documents section");
  }
  if (places === null) return findDocument(reads, plan, section, { key: goldKey }, page);
  const place = await findPlace(reads, places, goldKey.slice(0, PNU_BYTES));
  if (place === null) return { kind: "absent" };
  const key = placeKey(place.unit, place.place, goldKey);
  return findDocument(reads, plan, section, { key, place: { ...place, suffix: goldKey.slice(PNU_BYTES) } }, page);
}

/// A synthetic two-entry pack's head, parsed and searched for a hit and a miss: the isolate's
/// startup runs the pack read path's first calls instead of its first request.
/// `true` when the search found the document and missed the absent key.
export function warmPackPath(pnu: string): boolean {
  const encoder = new TextEncoder();
  const next = `${pnu.slice(0, -1)}1`;
  const header = encoder.encode(JSON.stringify({ format_version: packPolicy.format_version, compression: "gzip", entry_count: 2, body_length: 2, key_length: PNU_BYTES }));
  const bytes = new Uint8Array(PREFIX_BYTES + header.length + 2 * (PNU_BYTES + ENTRY_TAIL_BYTES) + 2);
  const view = new DataView(bytes.buffer);
  bytes.set(magic, 0);
  view.setUint16(8, packPolicy.format_version, true);
  view.setUint32(12, header.length, true);
  view.setUint32(16, 2 * (PNU_BYTES + ENTRY_TAIL_BYTES), true);
  bytes.set(header, PREFIX_BYTES);
  for (const [i, key] of [pnu, next].entries()) {
    const at = PREFIX_BYTES + header.length + i * (PNU_BYTES + ENTRY_TAIL_BYTES);
    bytes.set(encoder.encode(key), at);
    view.setUint32(at + PNU_BYTES, i, true);
    view.setUint32(at + PNU_BYTES + 4, 1, true);
    bytes[at + PNU_BYTES + 8] = STATE_DOCUMENT;
  }
  const head = parseHead(bytes.subarray(0, headLength(bytes)), "warm-up");
  return head !== null && findEntry(head, pnu) !== null && findEntry(head, `${pnu.slice(0, -1)}9`) === null;
}
