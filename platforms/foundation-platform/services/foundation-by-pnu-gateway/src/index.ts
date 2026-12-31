import { corsHeaders, parseAllowedOrigins, preflight, withCors } from "@perfectory/edge-worker/cors";
import { edition as editionFile, editionPolicy } from "@perfectory/edge-worker/edition";
import { type FileSource, heldFile } from "@perfectory/edge-worker/held-file";
import connectionContract from "../../../config/r2-connections.contract.json";
import { tooManyRequests, type VisitorRateLimit, visitorRateLimitBinding, visitorSpent } from "@perfectory/edge-worker/visitor";
import documents from "./documents.json";
import {
  answerCacheResponse,
  answerCacheUrl,
  answerFromCache,
  PackFormatError,
  PackReadUnavailable,
  type PackReads,
  packReads,
  DATA_THROUGH_HEADER,
  keyedByOf,
  parseSectionPacks,
  previewPlan,
  resolvePacks,
  type PackPlan,
  packKey,
  ReadTrace,
  warmPackPath,
  type Resolved,
  withRetry,
} from "./packs";
import {
  beforeChangeOf,
  cacheOrigin,
  LANE,
  laneOfPath,
  LANES,
  lanePacks,
  listOf,
  OWN,
  packPolicy,
  PARCEL,
  PAUSED,
  PNU_KEYED_FORMAT,
  policy,
  type ServedLane,
} from "./lane";
import { type Closed, closedFile, closedPlaces, closedPolicy, NOTHING_CLOSED } from "./closed";
import originals from "./originals.json";
import { underOtherCode } from "./renumbered";
import { recordsReadableDocuments, subjectOfLane } from "./schemas";

const patchPolicy = connectionContract.by_pnu_serving_patches;
const pagesPolicy = packPolicy.read_path.request_cpu_budget.pages;
// Content-addressed media served on the parcel edge only: the URL
// path is the R2 key and the file name is the content hash, so it answers public and immutable. This
// one source serves several lanes; only the lane the media policy names (parcel) answers it, off the
// lakehouse bucket the lane already binds.
const mediaPolicy = connectionContract.parcel_media;
const mediaPath = new RegExp(`^/(?:${mediaPolicy.path_pattern})$`);
const markedPath = new RegExp(`^/(?:${mediaPolicy.marked.path_pattern})$`);
/// The collected originals kept in the served folder that the edge does not serve, by the digest of their file name's hash.
const originalFiles = new Set<string>(originals.files);
/// A document in the served folder is served only where it is named, so one nobody listed stays shut (documents.json).
const documentPath = /^media\/display\/.*\.(?:pdf|hwpx?)$/;
const namedDocuments = new Set<string>(documents.files);
/// The display sizes a listing photo is served at, by the options its address names: each contract width in each format
/// that reaches it, written as Cloudflare's own transformation URLs write them.
const photoSizes = new Map<string, RequestInitCfPropertiesImage>(
  mediaPolicy.display.formats.flatMap(({ format, max_width }) =>
    mediaPolicy.display.widths
      .filter((width) => width <= (max_width ?? width))
      .map((width) => {
        const { fit, metadata } = mediaPolicy.display;
        const image = { width, fit, format, metadata } as RequestInitCfPropertiesImage;
        return [`width=${width},fit=${fit},format=${format},metadata=${metadata}`, image] as const;
      }),
  ),
);
/// A size of a listing photo: its options, the end and the signature of a pass where one is shown, and the photo.
const sizedPath = new RegExp(
  `^/${mediaPolicy.marked.sized_prefix}([^/]+)(?:/([0-9]{10})\\.([0-9a-f]{64}))?(/${mediaPolicy.marked.path_pattern})$`,
);
/// What the listing service signs its passes with, as text: `null` while it has made none. Another text is refused: an
/// empty key would let anyone sign.
const passKey = heldFile("pass-key", 60, (text) => {
  if (text === "null") return null;
  if (!/^[0-9a-f]{64}$/.test(text)) throw new Error("the pass key is not one this Worker reads");
  return text;
});
/// The manifest schemas this Worker resolves: the v2 envelope, 3, the
/// `section_packs` block it can carry, and the block whose sections name a parts
/// index. The publisher asks for this list at `request_path.capabilities`
/// before it writes the first manifest of a newer schema.
const MANIFEST_SCHEMA_VERSIONS = [
  2,
  packPolicy.manifest_section_packs_schema_version,
  packPolicy.manifest_section_packs_parted_schema_version,
] as const;
const pnuPattern = new RegExp(`^(?:${policy.object_key.pnu_pattern})$`);
/// The prefix lengths a 19-digit PNU can have. A manifest declares its own; the contract's
/// `pnu_prefix_length` and `max_patches` bind only the publisher writing the next manifest, so
/// tuning them never makes the live manifest unreadable. What the Worker holds
/// every manifest to is the fixed `manifest_patch_ceiling`.
const PNU_PREFIX_LENGTHS = { min: 1, max: 19 } as const;
// A synthetic cache identity for a lane's list: its R2 key is not a public URL of this Worker, and caching under a
// request URL would let a client shape the cache.
function manifestCacheUrl(list: string): string {
  return `${cacheOrigin}/serving-manifest/${list}`;
}

interface Env {
  [binding: string]: string | Pick<R2Bucket, "get"> | Pick<WorkerVersionMetadata, "id"> | VisitorRateLimit;
}

interface ServingPatch {
  generation: number;
  prefixes: ReadonlySet<string>;
}

/// What one manifest serves: a base generation and its patches, newest first.
interface ServingPlan {
  base: number;
  /// The length of every prefix in `patches`, as the manifest declares it.
  prefixLength: number;
  patches: readonly ServingPatch[];
  /// Names the served state in the per-PNU edge cache key, so a new patch or base never answers
  /// from a response cached under the previous one.
  fingerprint: string;
  /// The section packs the lane serves from; a manifest without them is an outage.
  packs?: PackPlan;
}

/// A canonical request: the key (a PNU, or a PNU and the lane's key suffix), and
/// the unpublished pack generation a preview asks for, with the probe run it is read in
/// (`g{N}-r{run}`): a preview keys its edge copies by the run, so each gate run's first read of a
/// document is an R2 read on both sides (2026-10-13: a baseline answered from edge copies an
/// earlier run left was timed against R2 reads).
interface CanonicalRequest {
  pnu: string;
  /// The page of a document too large for one request: 1 for the PNU's own path,
  /// `n` for `<pnu>/<n>`.
  page: number;
  previewGeneration: number | null;
  previewRun: string | null;
  /// A manifest-history file name (`<published>-<sha256>`): a preview version serves that recorded
  /// state exactly, its generations and pack patches (the rollback rehearsal).
  previewState: string | null;
}

const previewPattern = new RegExp(
  `^\\?${packPolicy.preview_query_parameter}=(?:g([1-9][0-9]{0,15})(?:-r([0-9a-z]{1,16}))?|h([0-9]{8}T[0-9]{6}Z-[0-9a-f]{64}))$`,
);

function canonicalRequest(url: URL, lane: ServedLane = OWN): CanonicalRequest | null {
  // The exact schema query separates v2 browser/edge caches from year-only documents; the preview
  // query names one unpublished pack generation (the cut-over gate's latency probe).
  const preview = url.search.match(previewPattern);
  // A lane may accept a query that names a document variant for browser and edge caches
  // (contract `request_path.accepted_queries`, the building lane's `schema=2`).
  const accepted = lane.acceptedQueries.some((query) => url.search === `?${query}`);
  if (url.search !== "" && !accepted && preview === null) return null;
  const prefix = lane.prefix;
  if (!url.pathname.startsWith(prefix)) return null;
  const candidate = url.pathname.slice(prefix.length);
  const previewGeneration = preview?.[1] === undefined ? null : Number(preview[1]);
  const previewRun = preview?.[2] ?? null;
  const previewState = preview?.[3] ?? null;
  if (lane.keySuffix !== null) {
    // `<pnu>/<suffix>`: the key is the two joined, as the bake writes it.
    const [pnu, suffix, ...rest] = candidate.split("/");
    if (pnu === undefined || suffix === undefined || rest.length > 0) return null;
    if (!pnuPattern.test(pnu) || !lane.keySuffix.test(suffix)) return null;
    return { pnu: `${pnu}${suffix}`, page: 1, previewGeneration, previewRun, previewState };
  }
  // `<pnu>/<page>`: a later page of a document served as pages; 2 to max_pages,
  // without a leading zero, so one page has one path.
  const [pnu = "", page, ...rest] = candidate.split("/");
  if (!pnuPattern.test(pnu) || rest.length > 0) return null;
  if (page === undefined) return { pnu, page: 1, previewGeneration, previewRun, previewState };
  const number = Number(page);
  if (!/^[1-9][0-9]?$/.test(page) || number < 2 || number > pagesPolicy.max_pages) return null;
  return { pnu, page: number, previewGeneration, previewRun, previewState };
}

function canonicalPnu(url: URL): string | null {
  return canonicalRequest(url)?.pnu ?? null;
}

function isGeneration(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 1;
}

/// The pointer is an outage boundary, not a data boundary: a PNU that was never baked is a
/// 404, but a manifest that cannot be read or does not validate means the whole lane is not
/// serving, and that must surface as 503 rather than as millions of spurious 404s.
function parseManifest(raw: unknown, lane: ServedLane = OWN): ServingPlan | null {
  if (typeof raw !== "object" || raw === null) return null;
  const manifest = raw as Record<string, unknown>;
  if (manifest.unit !== lane.unit) return null;
  if (manifest.schema_version !== 2 || !isGeneration(manifest.base_generation)) return null;
  const prefixLength = manifest.pnu_prefix_length;
  if (
    typeof prefixLength !== "number" ||
    !Number.isSafeInteger(prefixLength) ||
    prefixLength < PNU_PREFIX_LENGTHS.min ||
    prefixLength > PNU_PREFIX_LENGTHS.max
  ) {
    return null;
  }
  const prefixPattern = new RegExp(`^[0-9]{${prefixLength}}$`);
  if (!Array.isArray(manifest.patches) || manifest.patches.length > patchPolicy.manifest_patch_ceiling) {
    return null;
  }
  const patches: ServingPatch[] = [];
  for (const entry of manifest.patches as unknown[]) {
    if (typeof entry !== "object" || entry === null) return null;
    const { generation, prefixes } = entry as Record<string, unknown>;
    if (!isGeneration(generation)) return null;
    const previous = patches.at(-1);
    if (previous !== undefined && previous.generation <= generation) return null;
    if (!Array.isArray(prefixes) || prefixes.length === 0) return null;
    if (!prefixes.every((prefix) => typeof prefix === "string" && prefixPattern.test(prefix))) {
      return null;
    }
    patches.push({ generation, prefixes: new Set(prefixes as string[]) });
  }
  const newest = patches[0];
  const plan: ServingPlan = {
    base: manifest.base_generation,
    prefixLength,
    patches,
    fingerprint: `${lane.cacheScope}${newest === undefined ? `v${manifest.base_generation}` : `v${manifest.base_generation}p${newest.generation}`}`,
  };
  if (manifest.section_packs === undefined) return plan;
  // A block this Worker cannot trust is an outage, never a silent fall back to objects.
  const packs = parseSectionPacks(manifest.section_packs, patchPolicy.manifest_patch_ceiling, lane);
  if (packs === null) return null;
  return { ...plan, packs, fingerprint: `${plan.fingerprint}-${packs.fingerprint}` };
}

/// The plan this isolate last parsed for each list, by the R2 entity tag of the manifest bytes it
/// was parsed from: a request whose manifest copy carries the same tag reuses it
/// instead of parsing the manifest again, whose patch unit lists grow with the data (2026-10-14:
/// 1.5-5.7 ms per request for the parcel manifest's 16,000 units). Freshness is still the edge
/// copy's: a new manifest arrives with a new tag.
const planMemory = new Map<string, { version: string; plan: ServingPlan }>();
const MANIFEST_VERSION_HEADER = "X-Manifest-Etag";

/// Forgets every parsed plan and the edition (tests, to stand for a new isolate).
function forgetPlans(): void {
  planMemory.clear();
  editionFile.forget();
  closedFile.forget();
  passKey.forget();
}

function parsedJson(text: string | undefined): unknown {
  try {
    return text === undefined ? null : JSON.parse(text);
  } catch {
    return null;
  }
}

/// Whether the manifest names packs or documents this build cannot answer from yet, as against one that makes no
/// sense: another build reads them, or they are keyed by place while the parcel lane's list has no index of places.
async function writtenAhead(reads: PackReads, raw: unknown, lane: ServedLane): Promise<boolean> {
  const block = (raw as { section_packs?: Record<string, unknown> } | null)?.section_packs;
  if (typeof block?.format_version !== "number" || typeof block.document_schema_version !== "string") return false;
  const keyedBy = keyedByOf(block.format_version);
  if (keyedBy === null || !recordsReadableDocuments(lane.name, block)) return true;
  return keyedBy === "place" && lane !== PARCEL && (await resolvePlan(reads, PARCEL)).packs?.keyedBy !== "place";
}

/// A small R2 object, read whole under the same bounded retries as the packs (contract `read_path.r2_retry_scope`):
/// one transient R2 error on the manifest answered 503 at once (2026-10-18).
function readWhole(reads: PackReads, section: string, key: string): Promise<{ text: string; etag: string } | null> {
  return withRetry(reads, { section, key, phase: "manifest" }, async () => {
    const got = await reads.bucket.get(key);
    return got === null || !("body" in got) ? null : { text: await got.text(), etag: got.etag };
  });
}

/// What `lane` serves in the request's edition.
async function resolvePlan(reads: PackReads, lane: ServedLane): Promise<ServingPlan> {
  const list = listOf(lane, reads.edition);
  const known = planMemory.get(list);
  const cached = await caches.default.match(manifestCacheUrl(list));
  if (cached !== undefined) {
    const version = cached.headers.get(MANIFEST_VERSION_HEADER);
    if (version !== null && version === known?.version) {
      // The copy's bytes are not read; cancelling them is not waited on (a teed body waits for its twin).
      void cached.body?.cancel().catch(() => undefined);
      return known.plan;
    }
    const plan = parseManifest(await cached.json().catch(() => null), lane);
    if (plan !== null) {
      if (version !== null) planMemory.set(list, { version, plan });
      return plan;
    }
  }
  const read = (key: string) =>
    readWhole(reads, "manifest", key).catch((error: unknown) => {
      throw new LaneOutage(error instanceof PackReadUnavailable ? "manifest-unavailable" : "unexpected");
    });
  let object = await read(list);
  if (object === null) throw new LaneOutage("manifest-absent");
  let raw = parsedJson(object.text);
  if (await writtenAhead(reads, raw, lane)) {
    // The lane was published in a pack format or documents this Worker does not read: it serves the state before
    // that change, which the publish kept (`manifest_before_change_key`), until the Worker that reads the new one is
    // deployed. The packs that state names are kept `superseded_generation_keep_days`.
    object = await read(beforeChangeOf(lane, list));
    raw = parsedJson(object?.text);
  }
  if (object === null) throw new LaneOutage("manifest-invalid");
  const plan = parseManifest(raw, lane);
  if (plan === null) throw new LaneOutage("manifest-invalid");
  planMemory.set(list, { version: object.etag, plan });
  const response = new Response(object.text, {
    headers: {
      "Cache-Control": `max-age=${policy.manifest_edge_cache_seconds}`,
      "Content-Type": policy.content_type,
      [MANIFEST_VERSION_HEADER]: object.etag,
    },
  });
  reads.ctx.waitUntil(caches.default.put(manifestCacheUrl(list), response));
  return plan;
}

/// A lane that cannot answer at all, in the class its 503 names (contract `read_path.outage_header`).
class LaneOutage extends Error {
  constructor(readonly outage: string) {
    super(outage);
  }
}

/// A 503 that says why (contract `read_path.outage_header`), live and preview alike.
function outageResponse(outage: string, status = 503): Response {
  return new Response(null, {
    status,
    headers: { "Cache-Control": "no-store", [packPolicy.read_path.outage_header]: outage },
  });
}

function matchesEtag(request: Request, etag: string): boolean {
  return (request.headers.get("If-None-Match") ?? "").split(",").some((entry) => {
    const candidate = entry.trim();
    return candidate === "*" || candidate.replace(/^W\//, "") === etag;
  });
}

/// Why a pack read became an outage, in the words the logs and `Server-Timing` use: an
/// inconsistency the data itself shows, or R2 not answering within the read policy.
function outageClass(error: unknown): string {
  if (error instanceof LaneOutage) return error.outage;
  if (error instanceof PackReadUnavailable) return "r2-unavailable";
  if (error instanceof PackFormatError) return "pack-inconsistent";
  return "unexpected";
}

/// `Server-Timing` (W3C) for a pack answer: R2 reads and the time spent waiting on them, where
/// each section's pack came from, and the whole request. Only a preview version says it.
function serverTiming(trace: ReadTrace | null, started: number, outcome: string): string {
  const parts = [`outcome;desc="${outcome}"`];
  if (trace !== null) {
    parts.push(`r2;dur=${trace.r2Ms};desc="gets=${trace.r2Gets} retries=${trace.retries}"`);
    for (const [section, source] of trace.sections) {
      parts.push(`pack-${section};dur=${trace.sectionR2Ms.get(section) ?? 0};desc="${source}"`);
    }
    // A parted section's index: read once per isolate, so named on its own.
    for (const [section, source] of trace.parts) {
      parts.push(`parts-${section};dur=${trace.partsR2Ms.get(section) ?? 0};desc="${source} gets=${trace.partsGets}"`);
    }
  }
  parts.push(`total;dur=${Date.now() - started}`);
  return parts.join(", ");
}

/// "This PNU has none" is an answer of the served state like its document, so a cache keeps it as long as the shared one
/// keeps a document (s-maxage): the seconds this Worker holds the manifest that decides it, here in the browser too.
const NOT_SERVED_CACHE = `public, max-age=${policy.manifest_edge_cache_seconds}`;

/// The plan of the `places` index a request finds its PNU's place in: the plan
/// itself when it is of the parcel lane (a preview's generation included), else the parcel lane's
/// served state, from the same bucket. `null` where the packs are keyed by PNU: they need none.
async function placesOf(reads: PackReads, plan: PackPlan): Promise<PackPlan | null> {
  if (plan.keyedBy === "pnu") return null;
  if (plan.lane.indexSections.length > 0) return plan;
  const parcel = await resolvePlan(reads, PARCEL);
  if (parcel.packs === undefined) throw new LaneOutage("no-place-index");
  return parcel.packs;
}

/// The joined document of a PNU from section packs: the same JSON the object
/// held, with the same headers, 404 semantics and edge caching under the served-state fingerprint.
async function packResponse(
  request: Request,
  reads: PackReads,
  plan: PackPlan,
  { pnu, page }: Pick<CanonicalRequest, "pnu" | "page">,
  origin: string | null,
  allowed: ReadonlySet<string>,
  timing: { started: number } | null,
  closing: Promise<Closed | null>,
): Promise<Response> {
  const closed = await closing;
  if (closed === null) return withCors(outageResponse("closed-unavailable"), origin, allowed);
  if (closed.lanes.has(plan.lane.name)) return withCors(outageResponse("closed", 403), origin, allowed);
  const notServed = closedPlaces(closed, plan.lane.name, plan.closedRevision);
  const paused = PAUSED.get(plan.lane.name) ?? 0;
  if (plan.sections.some((section) => section.generation <= paused)) {
    return withCors(outageResponse("paused", 403), origin, allowed);
  }
  const timed = (response: Response, outcome: string): Response => {
    if (timing !== null) response.headers.set("Server-Timing", serverTiming(reads.trace, timing.started, outcome));
    return response;
  };
  let resolved: Resolved;
  try {
    // The place a PNU is of comes from the parcel lane's `places` index, so
    // the served state an answer is copied under names both.
    const places = await placesOf(reads, plan);
    const state = places === null || places === plan ? plan.fingerprint : `${plan.fingerprint}~${places.fingerprint}`;
    // An edge copy does not say whose document it is, so none made before a place of this lane was closed is read.
    const fingerprint = notServed.size === 0 ? state : `${state}~c${closed.revision}`;
    // A PNU read before under this served state is one edge lookup, as on the object path; a
    // tombstone or an absence is never copied, so only documents answer from here.
    const cached = await answerFromCache(fingerprint, pnu, page);
    if (cached !== null) {
      reads.trace.note(lanePacks.anchor_section, "edge-answer");
      resolved = { kind: "document", ...cached };
    } else {
      resolved = await resolvePacks(reads, plan, places, pnu, page);
      if (places === null && resolved.kind !== "document") {
        // Every page of a document is found this way, so its pages come from one number.
        const other = await underOtherCode(reads.ctx, pnu);
        const there = other === null ? resolved : await resolvePacks(reads, plan, null, other, page);
        if (there.kind === "document") resolved = there;
      }
      // Packs keyed by number do not say whose document it is, so none of the lane's is served while a place is closed.
      if (resolved.kind === "document" && notServed.size > 0 && (resolved.place === undefined || notServed.has(resolved.place))) {
        return withCors(outageResponse("closed", 403), origin, allowed);
      }
      if (resolved.kind === "document") {
        reads.ctx.waitUntil(caches.default.put(answerCacheUrl(fingerprint, pnu, page), answerCacheResponse(resolved)));
      }
    }
  } catch (error) {
    const outage = outageClass(error);
    console.log(
      JSON.stringify({
        event: "pack_outage",
        error_class: outage,
        message: (error instanceof Error ? error.message : String(error)).slice(0, 200),
        sections: Object.fromEntries(reads.trace.sections),
        failures: reads.trace.failures,
        r2_gets: reads.trace.r2Gets,
        r2_ms: reads.trace.r2Ms,
      }),
    );
    return withCors(
      timed(outageResponse(outage), outage),
      origin,
      allowed,
    );
  }
  if (resolved.kind === "absent") {
    return withCors(
      timed(new Response(null, { status: 404, headers: { "Cache-Control": NOT_SERVED_CACHE } }), "absent"),
      origin,
      allowed,
    );
  }
  if (resolved.kind === "tombstone") {
    return withCors(
      timed(
        new Response(`${JSON.stringify({ error: "deleted", pnu })}\n`, {
          status: 404,
          headers: { "Cache-Control": NOT_SERVED_CACHE, "Content-Type": policy.content_type },
        }),
        "tombstone",
      ),
      origin,
      allowed,
    );
  }
  // The member is the served document's gzip, exactly as the object lane served it uncompressed:
  // it goes out as it is, nothing decompressed or parsed, to every client. One that
  // does not accept gzip is answered by the edge's own conversion, which weakens the tag of what
  // it converts: the Worker spends no CPU on a body, whose size it does not bound
  // (a building document reaches 11.5 MB decompressed, 5.8 ms of gunzip per MB).
  // The tag names the edition too: a cache that is told 304 may keep the headers it has, the edition's name among them.
  const etag = `"${reads.edition === null ? "" : `${reads.edition.name}.`}${resolved.etag}"`;
  const headers = corsHeaders(origin, allowed);
  headers.set("Cache-Control", policy.cache_control);
  headers.set("Content-Type", policy.content_type);
  headers.set("ETag", etag);
  headers.set("X-Content-Type-Options", "nosniff");
  headers.append("Vary", "Accept-Encoding");
  if (plan.dataThrough !== "") {
    headers.set(DATA_THROUGH_HEADER, plan.dataThrough);
    if (headers.has("Access-Control-Expose-Headers")) headers.append("Access-Control-Expose-Headers", DATA_THROUGH_HEADER);
  }
  if (matchesEtag(request, etag)) {
    return timed(new Response(null, { status: 304, headers }), "not-modified");
  }
  headers.set("Content-Encoding", "gzip");
  headers.set("Content-Length", resolved.member.byteLength.toString());
  const body = request.method === "HEAD" ? null : resolved.member;
  return timed(new Response(body, { status: 200, headers, encodeBody: "manual" }), "document");
}

/// What the lane reads: its manifest schemas, its pack formats and the document schemas of a lane the
/// schema registry lists (`null` for another), which a rollback asks before it steps back over a change of them.
function capabilities(lane: ServedLane): Response {
  const documents = subjectOfLane(lane.name);
  return new Response(
    `${JSON.stringify({
      unit: lane.unit,
      manifest_schema_versions: MANIFEST_SCHEMA_VERSIONS,
      pack_format_versions: [PNU_KEYED_FORMAT, packPolicy.format_version],
      document_schema_versions: documents === null ? null : [...documents.strings],
    })}\n`,
    {
      headers: {
        "Cache-Control": "no-store",
        "Content-Type": policy.content_type,
        "X-Content-Type-Options": "nosniff",
      },
    },
  );
}

/// Every answer names the Worker version that produced it (`version_header`), so a
/// canary step counts its pinned reads by the version that served them. Set on the answer as it
/// leaves: an edge copy is shared by every version and never carries one.
function withVersion(response: Response, env: Env): Response {
  const version = workerVersion(env);
  if (version === null) return response;
  // A copy: a cache hit's headers are immutable, and setting one threw (500 on every cached photo).
  const versioned = new Response(response.body, response);
  versioned.headers.set(policy.version_header, version);
  return versioned;
}

/// This Worker version's id from the version metadata binding, `null` when it holds none.
function workerVersion(env: Env): string | null {
  const metadata = env[policy.version_metadata_binding];
  if (typeof metadata === "object" && "id" in metadata && typeof metadata.id === "string" && metadata.id !== "") {
    return metadata.id;
  }
  return null;
}

/// A content-addressed media blob served on the parcel edge: the
/// request path is the R2 key under the lakehouse bucket this Worker already binds, the file name is
/// the content hash, so it answers public and immutable with no new host. `null` when the path is
/// not a media path (the request then falls through to the by-PNU lanes). Read only — never
/// put/list/delete — so the Worker keeps its pack-only stance.
async function serveMedia(request: Request, env: Env, ctx: ExecutionContext, url: URL): Promise<Response | null> {
  if (LANE !== mediaPolicy.lane) return null;
  const sized = sizedPath.exec(url.pathname);
  const marked = sized !== null || markedPath.test(url.pathname);
  if (!marked && (url.search !== "" || !mediaPath.test(url.pathname))) return null;
  if (!["GET", "HEAD"].includes(request.method)) {
    return new Response(null, { status: 405, headers: { Allow: "GET, HEAD" } });
  }
  const bucket = env[mediaPolicy.r2_binding];
  if (typeof bucket !== "object" || bucket === null || !("get" in bucket)) {
    return new Response(null, { status: 500 });
  }
  // Asked for every address of a file, and before the edge cache, which may still hold a copy.
  const reads = packReads(bucket, ctx);
  try {
    const hash = url.pathname.slice(url.pathname.lastIndexOf("/") + 1, url.pathname.lastIndexOf("."));
    if ((await closedNow(reads)).files.has(hash)) {
      return new Response(null, { status: 404, headers: { "Cache-Control": "no-store" } });
    }
  } catch {
    return outageResponse("closed-unavailable");
  }
  if (sized !== null) {
    const [, options = "", ends, signature, photo = ""] = sized;
    const image = photoSizes.get(options);
    if (image === undefined || url.search !== "") return noPhoto();
    const size = { url, image, photo };
    if (ends === undefined || signature === undefined) return publicPhoto(request, reads, size);
    return passedPhoto(request, reads, size, { ends, signature });
  }
  if (marked) return photoFile(bucket, url);
  const key = url.pathname.slice(1);
  if (await isShut(key)) return new Response(null, { status: 404, headers: { "Cache-Control": "no-store" } });
  const cacheRequest = new Request(url.toString());
  if (request.method === "GET") {
    const cached = await caches.default.match(cacheRequest);
    if (cached !== undefined) return cached;
  }
  const object = await bucket.get(key, { onlyIf: request.headers });
  if (object === null) return new Response(null, { status: 404 });
  const headers = new Headers();
  object.writeHttpMetadata(headers);
  headers.set("Cache-Control", mediaPolicy.cache_control);
  headers.set("ETag", object.httpEtag);
  headers.set("X-Content-Type-Options", "nosniff");
  if (!("body" in object)) return new Response(null, { status: 304, headers });
  headers.set("Content-Length", object.size.toString());
  const response = new Response(object.body, { status: 200, headers });
  if (request.method === "GET") ctx.waitUntil(caches.default.put(cacheRequest, response.clone()));
  return response;
}

/// Whether the edge keeps a stored file to itself: a collected original (originals.json), or a document nobody named.
async function isShut(key: string): Promise<boolean> {
  const hash = key.slice(key.lastIndexOf("/") + 1, key.lastIndexOf("."));
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(hash)));
  const name = Array.from(digest.subarray(0, 6), (byte) => byte.toString(16).padStart(2, "0")).join("");
  return originalFiles.has(name) || (documentPath.test(key) && !namedDocuments.has(name));
}

const noPhoto = (): Response => new Response(null, { status: 404 });

/// A display size of a listing photo, and the address it was asked at.
interface PhotoSize {
  url: URL;
  image: RequestInitCfPropertiesImage;
  /// The photo's key after a slash.
  photo: string;
}

/// The name of a listing photo's file, which its marker has too.
const photoName = (photo: string): string => photo.slice(photo.lastIndexOf("/") + 1);

/// A size of a listing photo a published listing names (`/<sized_prefix><options>/<the photo's key>`): its marker says
/// so. The store is asked on a miss of the edge cache alone, so views add no R2 read.
async function publicPhoto(request: Request, { bucket, ctx }: PackReads, size: PhotoSize): Promise<Response> {
  const cacheRequest = new Request(size.url.toString());
  // The browser asks again at every view (max-age=0). An address names one file at one size, so its tag is the file's
  // name, and the cache answers 304 to a request that holds it.
  const held = request.headers.get("If-None-Match");
  const cached = await caches.default.match(
    held === null ? cacheRequest : new Request(cacheRequest, { headers: { "If-None-Match": held } }),
  );
  if (cached !== undefined) return request.method === "HEAD" ? new Response(null, cached) : cached;
  if ((await bucket.get(`${mediaPolicy.marked.marker_prefix}${photoName(size.photo)}`)) === null) return noPhoto();
  const response = await sizedPhoto(bucket, size, mediaPolicy.marked.cache_control);
  if (response.ok) ctx.waitUntil(caches.default.put(cacheRequest, response.clone()));
  return request.method === "HEAD" ? new Response(null, response) : response;
}

/// What the listing service gives one who may see a listing the public does not: until when it opens the photo, in Unix
/// seconds, and the signature of that and the photo.
interface Pass {
  ends: string;
  signature: string;
}

/// A size of a listing photo for who holds its pass (`<options>/<ends>.<signature>/<the photo's key>`). The edge keeps
/// none of these: a copy would outlive the pass.
async function passedPhoto(request: Request, reads: PackReads, size: PhotoSize, pass: Pass): Promise<Response> {
  const left = Number(pass.ends) - Math.ceil(Date.now() / 1000);
  let opens: boolean;
  try {
    opens = left > 0 && (await isSigned(reads, pass, size.photo));
  } catch {
    return outageResponse("pass-key-unavailable");
  }
  if (!opens) return new Response(null, { status: 404, headers: { "Cache-Control": "no-store" } });
  const response = await sizedPhoto(reads.bucket, size, `private, max-age=${left}`);
  return request.method === "HEAD" ? new Response(null, response) : response;
}

/// Whether the listing service signed `pass` for `photo` (contract `parcel_media.marked`). It throws where the key was never
/// read and cannot be read now.
async function isSigned(reads: PackReads, pass: Pass, photo: string): Promise<boolean> {
  const text = await passKey.served(fileSource(reads, "pass-key", mediaPolicy.marked.pass_key));
  if (text === null) return false;
  const bytes = new TextEncoder();
  const key = await crypto.subtle.importKey("raw", bytes.encode(text), { name: "HMAC", hash: "SHA-256" }, false, ["verify"]);
  const signature = Uint8Array.from(pass.signature.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));
  return crypto.subtle.verify("HMAC", key, signature, bytes.encode(`${pass.ends}${photo}`));
}

/// A size made at the edge from the stored file. R2 gives every write of an object its own random version, and only a
/// reader of the bucket sees it, so an address with the file's version is one nobody else has. It is the same however the
/// photo was opened, so a size of it is one transformation of the month.
async function sizedPhoto(
  bucket: Pick<R2Bucket, "get">,
  { url, image, photo }: PhotoSize,
  cacheControl: string,
): Promise<Response> {
  // One byte: the version is wanted, not the file.
  const stored = await bucket.get(photo.slice(1), { range: { offset: 0, length: 1 } });
  if (stored === null) return noPhoto();
  const made = await fetch(new URL(`${photo}?version=${stored.version}`, url), { cf: { image } });
  const type = made.headers.get("Content-Type") ?? "";
  if (!made.ok || !type.startsWith("image/")) {
    console.error(JSON.stringify({ message: "a listing photo's size was not made", status: made.status, image }));
    return new Response(null, { status: 502, headers: { "Cache-Control": "no-store" } });
  }
  // Its own headers alone: nothing the transformation or the stored file says travels with it.
  const headers = new Headers({
    "Content-Type": type,
    "Cache-Control": cacheControl,
    ETag: `"${photoName(photo)}"`,
    "X-Content-Type-Options": "nosniff",
  });
  return new Response(made.body, { status: 200, headers });
}

/// A listing photo's stored file, for the edge's own transformation alone: the address must name the file's version.
/// Everyone else has no such file.
async function photoFile(bucket: Pick<R2Bucket, "get">, url: URL): Promise<Response> {
  if (!url.search.startsWith("?version=")) return noPhoto();
  const object = await bucket.get(url.pathname.slice(1));
  if (object === null || url.search !== `?version=${object.version}`) return noPhoto();
  const headers = new Headers({ "Cache-Control": "public, max-age=3600", "X-Content-Type-Options": "nosniff" });
  headers.set("Content-Type", object.httpMetadata?.contentType ?? "application/octet-stream");
  headers.set("Content-Length", object.size.toString());
  return new Response(object.body, { status: 200, headers });
}

/// How this Worker reads a small file it holds (`heldFile`).
function fileSource(reads: PackReads, name: string, key: string): FileSource {
  return {
    read: async () => (await readWhole(reads, name, key))?.text ?? null,
    copyUrl: `${cacheOrigin}/serving-${name}`,
    ctx: reads.ctx,
  };
}

const editionSource = (reads: PackReads) => fileSource(reads, "edition", editionPolicy.object_key);

/// What is not served now. It throws only where the file was never read and cannot be read now.
async function closedNow(reads: PackReads): Promise<Closed> {
  return (await closedFile.served(fileSource(reads, "closed", closedPolicy.object_key))) ?? NOTHING_CLOSED;
}

/// `answer` in the edition in service, whose name it then carries. It is found in the last edition read while the file
/// is asked again, so a request waits for the file alone only when the edition has changed.
async function inServedEdition(reads: PackReads, answer: (reads: PackReads) => Promise<Response>): Promise<Response> {
  const source = editionSource(reads);
  const held = await editionFile.held(source);
  const early = held === null ? null : answer({ ...reads, edition: held.file });
  early?.catch(() => undefined);
  // Never read before and not now either: every list is where it always was.
  const edition = await editionFile.served(source).catch(() => null);
  const same = early !== null && edition?.name === held?.file?.name;
  const response = await (same ? early : answer({ ...reads, edition }));
  if (edition !== null) response.headers.set(editionPolicy.header, edition.name);
  return response;
}

/// The edition file (contract `serving_edition.request_path`). That it cannot be read is never said as "there is none".
async function editionAnswer(request: Request, reads: PackReads): Promise<Response> {
  if (!["GET", "HEAD"].includes(request.method)) return new Response(null, { status: 405, headers: { Allow: "GET, HEAD" } });
  const headers = { "Cache-Control": "no-store", "Content-Type": policy.content_type, "X-Content-Type-Options": "nosniff" };
  try {
    const edition = await editionFile.served(editionSource(reads));
    if (edition === null) return new Response(null, { status: 404, headers: { "Cache-Control": "no-store" } });
    return new Response(request.method === "HEAD" ? null : edition.text, { headers });
  } catch {
    return outageResponse("edition-unavailable");
  }
}

async function fetchByPnu(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  return withVersion(await answerByPnu(request, env, ctx), env);
}

async function answerByPnu(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
): Promise<Response> {
  const started = Date.now();
  const url = new URL(request.url);
  // Content-addressed media answers before the by-PNU lanes; a
  // path that is not a media path falls through to them.
  const media = await serveMedia(request, env, ctx, url);
  if (media !== null) return media;
  const bucket = env[policy.r2_binding];
  const reads = typeof bucket === "object" && "get" in bucket ? packReads(bucket, ctx) : null;
  if (url.pathname === editionPolicy.request_path && url.search === "") {
    return reads === null ? new Response(null, { status: 500 }) : editionAnswer(request, reads);
  }
  // One Worker serves its own lane and the lanes derived from its block.
  const lane = laneOfPath(url.pathname);
  if (lane === null) return new Response(null, { status: 404 });
  if (url.pathname === lane.capabilities && url.search === "" && ["GET", "HEAD"].includes(request.method)) {
    return capabilities(lane);
  }
  const canonical = canonicalRequest(url, lane);
  if (canonical === null) return new Response(null, { status: 404 });
  if (!["GET", "HEAD", "OPTIONS"].includes(request.method)) {
    return new Response(null, {
      status: 405,
      headers: { Allow: "GET, HEAD, OPTIONS" },
    });
  }

  const rawAllowedOrigins = env[policy.allowed_origins_binding];
  if (typeof rawAllowedOrigins !== "string" || reads === null) return new Response(null, { status: 500 });
  const allowed = parseAllowedOrigins(rawAllowedOrigins);
  if (allowed === null) return new Response(null, { status: 500 });
  const origin = request.headers.get("Origin");
  if (origin !== null && !allowed.has(origin)) return new Response(null, { status: 403 });
  if (request.method === "OPTIONS") return preflight(request, origin, allowed);
  // Each visitor's allowance (contract visitor_rate_limit, W139b): counted before any manifest or pack read.
  // A lane no load test asks (unit-price) has no token: every request it gets is counted.
  const loadToken = "load_token_binding" in policy ? env[policy.load_token_binding] : undefined;
  if (await visitorSpent(request, env[visitorRateLimitBinding], loadToken)) {
    return tooManyRequests(corsHeaders(origin, allowed));
  }
  // One request, one edition, one R2 deadline: every list and pack it reads shares them.
  return inServedEdition(reads, (inEdition) => laneAnswer(request, env, inEdition, lane, canonical, origin, allowed, started));
}

/// The answer of `lane` to a canonical request, in the edition `reads` names.
async function laneAnswer(
  request: Request,
  env: Env,
  reads: PackReads,
  lane: ServedLane,
  canonical: CanonicalRequest,
  origin: string | null,
  allowed: ReadonlySet<string>,
  started: number,
): Promise<Response> {
  const { previewGeneration, previewRun, previewState } = canonical;
  // A preview version's read of an unpublished generation (the cut-over gate's probe) is planned
  // from the generation alone, never from the manifest: a pack-only lane has no manifest until
  // its first publish, which that very gate opens. 2026-10-13 every zoning probe read answered
  // 503 here, the manifest read failing first.
  const timing = env[lanePacks.preview_binding] === "true" ? { started } : null;
  // Read beside the lane's list. Only the lanes whose documents name people wait for a file that was never read.
  const closing = closedNow(reads).catch(() => (closedPolicy.lanes_that_wait.includes(lane.name) ? null : NOTHING_CLOSED));
  if (previewGeneration !== null && timing !== null) {
    const preview = previewPlan(previewGeneration, workerVersion(env), lane, previewRun);
    return packResponse(request, reads, preview, canonical, origin, allowed, timing, closing);
  }
  // One recorded manifest state, served exactly as its packs and patches say, so the
  // rollback rehearsal reads the state a rollback would serve. Only a preview version reads the
  // history; the live route never does and answers 404.
  if (previewState !== null) {
    const missing = () => withCors(new Response(null, { status: 404, headers: { "Cache-Control": "no-store" } }), origin, allowed);
    if (timing === null) return missing();
    const stored = await reads.bucket.get(`${lane.manifestHistoryDir}/${previewState}.json`).catch(() => null);
    const recorded = stored === null || !("body" in stored) ? null : parseManifest(await stored.json().catch(() => null), lane);
    if (recorded?.packs === undefined) return missing();
    const state = { ...recorded.packs, fingerprint: `${recorded.packs.fingerprint}-preview-h-${workerVersion(env) ?? "local"}` };
    return packResponse(request, reads, state, canonical, origin, allowed, timing, closing);
  }

  let plan: ServingPlan;
  try {
    plan = await resolvePlan(reads, lane);
  } catch (error) {
    const outage = error instanceof LaneOutage ? error.outage : "unexpected";
    console.log(JSON.stringify({ event: "lane_outage", error_class: outage, failures: reads.trace.failures }));
    return withCors(outageResponse(outage), origin, allowed);
  }

  // Every lane answers from section packs or not at all: the pack bake
  // no longer writes the per-PNU objects, so a manifest without packs is an outage, never an
  // object read. The rollback lever is the previous pack state, published as a manifest.
  const packs = plan.packs;
  // The live route serves a named generation only when the manifest already names it.
  if (previewGeneration !== null) {
    if (packs === undefined || !packs.sections.every((section) => section.generation === previewGeneration)) {
      return withCors(new Response(null, { status: 404, headers: { "Cache-Control": "no-store" } }), origin, allowed);
    }
  }
  if (packs === undefined) return withCors(outageResponse("no-section-packs"), origin, allowed);
  // The per-PNU edge copy is the member itself under the pack plan's fingerprint (packResponse).
  return packResponse(request, reads, packs, canonical, origin, allowed, timing, closing);
}

/// The request path's pure steps, run once per isolate at startup: global scope
/// has its own startup CPU limit, so a request's CPU no longer carries their first calls. A
/// measuring Worker, same hour, about 600 fresh isolates a side (2026-10-15): the isolate's first
/// document request p50/p90/p99 9/14/19 ms before, 7/13/17 ms after, mean 9.8 -> 8.3 ms; warm
/// requests unchanged. The I/O a first request also pays (first R2 and cache use) cannot run here.
/// `true` when every step answered as it does for a request.
function warmRequestPath(): boolean {
  // The reserved region (99999): never a real parcel.
  const pnu = "9999910100100010000";
  let answered = warmPackPath(pnu);
  for (const lane of LANES) {
    const url = new URL(`${cacheOrigin}${lane.prefix}${pnu}?${packPolicy.preview_query_parameter}=g1-rwarm`);
    answered &&= laneOfPath(url.pathname) === lane && canonicalRequest(url, lane)?.pnu === pnu;
    const plan = previewPlan(1, "warm-up", lane, "warm");
    answerCacheUrl(plan.fingerprint, pnu);
    for (const section of plan.sections) packKey(section, null, pnu.slice(0, plan.unitLength), lane.packRoot);
  }
  const allowed = parseAllowedOrigins("https://warm-up.invalid");
  answered &&= allowed !== null && corsHeaders("https://warm-up.invalid", allowed).has("Access-Control-Allow-Origin");
  serverTiming(new ReadTrace(), Date.now(), "document");
  new Response(new Uint8Array(1), { headers: { "Content-Encoding": "gzip", ETag: '"warm-up"' } });
  return answered;
}

try {
  warmRequestPath();
} catch {
  // A warm-up that fails never stops the Worker: its first request pays the first calls instead.
}

export default {
  fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    return fetchByPnu(request, env, ctx);
  },
};

export {
  canonicalPnu,
  forgetPlans,
  canonicalRequest,
  fetchByPnu,
  MANIFEST_SCHEMA_VERSIONS,
  parseManifest,
  warmRequestPath,
};
