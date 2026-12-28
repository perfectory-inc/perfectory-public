import { type Edition, editionPolicy } from "@perfectory/edge-worker/edition";
import connectionContract from "../../../config/r2-connections.contract.json";

/// The by-PNU lane this build serves, fixed when the Worker is bundled: Wrangler's
/// `define` in `wrangler.<lane>.jsonc`, vitest's in `vitest.config.ts`. One source serves every
/// lane; the Workers differ only in the contract block they read: the parcel and building blocks,
/// or a pack-only lane of the contract's `by_pnu_lanes` written whole.
declare const __FOUNDATION_BY_PNU_LANE__: string;

export const LANE = __FOUNDATION_BY_PNU_LANE__;

const gateways = {
  building: connectionContract.building_by_pnu_gateway,
  parcel: connectionContract.parcel_by_pnu_gateway,
  ...connectionContract.by_pnu_lanes,
} as const;

type Gateway = typeof connectionContract.parcel_by_pnu_gateway;

function laneBlock(lane: string): Gateway {
  const block = (gateways as Record<string, unknown>)[lane];
  if (typeof block !== "object" || block === null || "host" in block) {
    throw new Error(`the contract names no by-PNU lane ${lane} with a Worker of its own`);
  }
  // This Worker has no object path: a lane that is not pack-only cannot be built.
  if (!("pack_only" in block) || block.pack_only !== true) {
    throw new Error(`the contract's by-PNU lane ${lane} is not pack_only; this Worker serves section packs only`);
  }
  return block as Gateway;
}

/// The lane's gateway block of `config/r2-connections.contract.json`: everything this Worker does
/// the same for every lane it serves (bindings, CORS, caching, version header).
export const policy = laneBlock(LANE);
/// The pack format the bakes write: keyed by place.
export const packPolicy = connectionContract.by_pnu_section_packs;
/// The format before it, keyed by the 19-digit PNU (and the lane's suffix). A list says which of the two it names; this
/// one goes, with `renumbered.ts`, when no list names it.
export const PNU_KEYED_FORMAT = 1;
/// The lane's section packs.
export const lanePacks = policy.section_packs;
/// A synthetic origin for this Worker's own edge cache entries: no client URL can name or shape it.
export const cacheOrigin = `https://${policy.worker_name}.invalid`;

/// What differs between the lanes one Worker serves: its own, and every `by_pnu_lanes` entry that
/// names this Worker's block as its `host`.
export interface ServedLane {
  name: string;
  /// The manifest's `unit`, as the publisher writes it (`ByPnuLane::unit`).
  unit: string;
  prefix: string;
  capabilities: string;
  acceptedQueries: readonly string[];
  manifestObject: string;
  /// Where the publisher keeps every manifest it replaced (a preview reads one state).
  manifestHistoryDir: string;
  packRoot: string;
  /// Prefixed to every served-state fingerprint, so two lanes' edge copies never share a key. The
  /// Worker's own lane keeps the bare fingerprint (and the edge copies it already has).
  cacheScope: string;
  /// A lane keyed narrower than a PNU (contract `document_key_suffix`): what follows
  /// the PNU in its key, requested as `<prefix><pnu>/<suffix>`. `null` for a lane keyed by PNU.
  keySuffix: RegExp | null;
  /// The lane's sections in contract order, and the index sections among them (the parcel lane's
  /// `places`, keyed by PNU). A lane derived from a block packs its documents only.
  sections: readonly string[];
  indexSections: readonly string[];
}

/// The index sections a gateway block's `section_packs` names.
function indexSectionsOf(packs: unknown): readonly string[] {
  const index = (packs as { index_sections?: unknown }).index_sections;
  if (index === undefined) return [];
  if (!Array.isArray(index) || !index.every((name) => typeof name === "string")) {
    throw new Error("section_packs.index_sections is not a list of section names");
  }
  return index as string[];
}

/// The contract's `document_key_suffix.pattern` of an entry, anchored; `null` when it names none.
export function keySuffixOf(entry: unknown): RegExp | null {
  const suffix = (entry as { document_key_suffix?: { pattern?: unknown } }).document_key_suffix;
  if (suffix === undefined) return null;
  if (typeof suffix.pattern !== "string") throw new Error("document_key_suffix names no pattern");
  return new RegExp(`^(?:${suffix.pattern})$`);
}

/// `path` with `{kind}/` inserted before its last `segment` segment (the publisher's `with_kind`).
function withKind(path: string, segment: string, kind: string): string {
  const parts = path.split("/");
  const at = parts.lastIndexOf(segment);
  if (at < 0) throw new Error(`${path} has no ${segment} segment to put a kind before`);
  parts.splice(at, 0, kind);
  return parts.join("/");
}

/// The paths of a lane derived from `host` (the publisher's `resolve_lane_entry`).
export function resolveLane(name: string, host: Gateway, kind: string, keySuffix: RegExp | null = null): ServedLane {
  return {
    name,
    unit: `${name}-by-pnu`,
    prefix: withKind(host.request_path.prefix, "by-pnu", kind),
    capabilities: withKind(host.request_path.capabilities, "by-pnu", kind),
    acceptedQueries: [],
    manifestObject: withKind(host.object_key.manifest_object, "by-pnu", kind),
    manifestHistoryDir: withKind(host.object_key.manifest_history_dir, "by-pnu", kind),
    packRoot: withKind(host.section_packs.root, "packs", kind),
    cacheScope: `${name}:`,
    keySuffix,
    sections: host.section_packs.sections.filter((section) => !indexSectionsOf(host.section_packs).includes(section)),
    indexSections: [],
  };
}

/// The lane this build is named for.
export const OWN: ServedLane = {
  name: LANE,
  unit: `${LANE}-by-pnu`,
  prefix: policy.request_path.prefix,
  capabilities: policy.request_path.capabilities,
  acceptedQueries: policy.request_path.accepted_queries as readonly string[],
  manifestObject: policy.object_key.manifest_object,
  manifestHistoryDir: policy.object_key.manifest_history_dir,
  packRoot: lanePacks.root,
  cacheScope: "",
  keySuffix: keySuffixOf(policy),
  sections: lanePacks.sections,
  indexSections: indexSectionsOf(lanePacks),
};

const parcelBlock = connectionContract.parcel_by_pnu_gateway;

/// The parcel lane, whose `places` index finds the place of every PNU a request names: this
/// Worker's own lane, or the parcel block's, read from the same bucket.
export const PARCEL: ServedLane =
  LANE === "parcel"
    ? OWN
    : {
        name: "parcel",
        unit: "parcel-by-pnu",
        prefix: parcelBlock.request_path.prefix,
        capabilities: parcelBlock.request_path.capabilities,
        acceptedQueries: [],
        manifestObject: parcelBlock.object_key.manifest_object,
        manifestHistoryDir: parcelBlock.object_key.manifest_history_dir,
        packRoot: parcelBlock.section_packs.root,
        cacheScope: "parcel:",
        keySuffix: null,
        sections: parcelBlock.section_packs.sections,
        indexSections: indexSectionsOf(parcelBlock.section_packs),
      };

const derived = Object.entries(connectionContract.by_pnu_lanes as Record<string, Record<string, unknown>>)
  .filter(([, entry]) => entry.host === `${LANE}_by_pnu_gateway`)
  .map(([name, entry]) => resolveLane(name, policy, String(entry.kind), keySuffixOf(entry)));

/// Every lane this Worker serves, its own first.
export const LANES: readonly ServedLane[] = [OWN, ...derived];

/// The lanes whose documents are built again, by the last pack generation this Worker refuses (403) on every hostname:
/// the next whole bake is served as soon as its list names it, and a step back to an older one is refused again.
/// A 404 would say the parcel has none, and a 503 is a fault the front door's error alarm counts.
export const PAUSED: ReadonlyMap<string, number> = new Map([
  ["parcel-court-auction", 6],
  ["parcel-public-auction", 16],
]);

/// Where the list of `lane` is in `edition`: where it always was, when the edition names none for it.
export function listOf(lane: ServedLane, edition: Edition | null): string {
  return edition?.files[`${editionPolicy.files.documents}${lane.name}`] ?? lane.manifestObject;
}

/// Where the publisher keeps the state a list had before its packs or documents changed form: in the lane's history, or
/// beside an edition's own list.
export function beforeChangeOf(lane: ServedLane, list: string): string {
  const folder = list === lane.manifestObject ? lane.manifestHistoryDir : list.slice(0, list.lastIndexOf("/"));
  return `${folder}/before-change.json`;
}

/// The lane a request path belongs to: the one whose prefix or capabilities path it is under.
export function laneOfPath(pathname: string): ServedLane | null {
  return LANES.find((lane) => pathname === lane.capabilities || pathname.startsWith(lane.prefix)) ?? null;
}
