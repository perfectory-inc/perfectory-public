// apps/web/lib/panel/codec.ts

import {
  BUILDING_ID_PATTERN,
  LAKEHOUSE_COMPLEX_ID_PATTERN,
  LISTING_ID_PATTERN,
  OF_PARCEL_PATTERN,
  PARCEL_NAME_PATTERN,
  REPORT_ID_PATTERN,
  SALE_ID_PATTERN,
  TOWN_ID_PATTERN,
} from "@/lib/identity/patterns";
import { ROUTES } from "@/lib/routes";
import type { PanelKind, PanelStack, PanelStackEntry, PanelView } from "./types";
import { EMPTY_STACK, PANEL_DEPTH_MAX } from "./types";

/**
 * Spec § 5 — URL = SSOT. 모든 string 파싱은 본 파일만.
 * `string.split('>')` ad-hoc 파싱은 lefthook lint 가 차단 (T6).
 */

export type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };

export const ParseError = {
  Malformed: "malformed",
  UnknownKind: "unknown_kind",
  UnknownView: "unknown_view",
  IdPatternViolation: "id_pattern_violation",
  DepthExceeded: "depth_exceeded",
} as const;
export type ParseError = (typeof ParseError)[keyof typeof ParseError];

export interface KindMeta {
  views: ReadonlySet<string>;
  idPattern: RegExp;
}

/**
 * SSOT for kind regex + valid views. spec § 5.3 + § 6. Exported for the test that every pair opens a panel.
 */
export const KINDS: Record<PanelKind, KindMeta> = {
  parcel: {
    views: new Set(["summary", "trades"]),
    idPattern: PARCEL_NAME_PATTERN,
  },
  listing: {
    views: new Set(["summary"]),
    idPattern: LISTING_ID_PATTERN,
  },
  complex: {
    views: new Set(["summary"]),
    idPattern: LAKEHOUSE_COMPLEX_ID_PATTERN,
  },
  building: {
    views: new Set(["summary"]),
    idPattern: BUILDING_ID_PATTERN,
  },
  town: {
    views: new Set(["summary"]),
    idPattern: TOWN_ID_PATTERN,
  },
  sale: {
    views: new Set(["summary"]),
    idPattern: SALE_ID_PATTERN,
  },
  report: {
    views: new Set(["summary"]),
    idPattern: REPORT_ID_PATTERN,
  },
  entrust: {
    views: new Set(["summary"]),
    idPattern: LISTING_ID_PATTERN,
  },
};

/** Views a parcel had once: what they showed is in its panel now, so an address kept from then opens that. */
const MOVED_INTO_SUMMARY = new Set(["parcel.buildings", "parcel.floors", "parcel.listings"]);

const VALID_KINDS = Object.keys(KINDS) as PanelKind[];

function isPanelKind(s: string): s is PanelKind {
  return (VALID_KINDS as string[]).includes(s);
}

export interface PanelStackCodec {
  CURRENT_VERSION: 1;
  serialize(stack: PanelStack): string;
  deserialize(s: string): Result<PanelStack, ParseError>;
}

function serializeEntry(e: PanelStackEntry): string {
  return `${e.kind}:${e.id}.${e.view}`;
}

function deserializeEntry(raw: string): Result<PanelStackEntry, ParseError> {
  // grammar: kind ':' id '.' view
  const colon = raw.indexOf(":");
  if (colon < 1) return { ok: false, error: ParseError.Malformed };
  const kind = raw.slice(0, colon);
  const rest = raw.slice(colon + 1);
  const lastDot = rest.lastIndexOf(".");
  if (lastDot < 1) return { ok: false, error: ParseError.Malformed };
  const id = rest.slice(0, lastDot);
  const said = rest.slice(lastDot + 1);
  const view = MOVED_INTO_SUMMARY.has(`${kind}.${said}`) ? "summary" : said;
  if (!id || !view) return { ok: false, error: ParseError.Malformed };
  if (!isPanelKind(kind)) return { ok: false, error: ParseError.UnknownKind };
  const meta = KINDS[kind];
  if (!meta.views.has(view)) return { ok: false, error: ParseError.UnknownView };
  if (!meta.idPattern.test(id)) return { ok: false, error: ParseError.IdPatternViolation };
  // Type-safe assembly: discriminated union narrows view per kind.
  return { ok: true, value: { kind, id, view: view as PanelView<PanelKind> } as PanelStackEntry };
}

export const g1Codec: PanelStackCodec = {
  CURRENT_VERSION: 1,
  serialize(stack: PanelStack): string {
    return stack.entries.map(serializeEntry).join(">");
  },
  deserialize(s: string): Result<PanelStack, ParseError> {
    if (s === "") return { ok: true, value: { v: 1, entries: [] } };
    const parts = s.split(">");
    if (parts.length > PANEL_DEPTH_MAX) {
      return { ok: false, error: ParseError.DepthExceeded };
    }
    const entries: PanelStackEntry[] = [];
    for (const p of parts) {
      const r = deserializeEntry(p);
      if (!r.ok) return r;
      entries.push(r.value);
    }
    return { ok: true, value: { v: 1, entries } };
  },
};

export const samePanel = (one: PanelStackEntry | undefined, other: PanelStackEntry): boolean =>
  one?.kind === other.kind && one.id === other.id && one.view === other.view;

/** The listing whose own address `pathname` is, if any. */
function listingAt(pathname: string): string | undefined {
  const id = pathname.split("/").at(-1) ?? "";
  const own = pathname === ROUTES.listings.detail(id) && LISTING_ID_PATTERN.test(id);
  return own ? id : undefined;
}

/** Whether it is the map's address: its own, or that of the one listing open on it. */
export const isMap = (pathname: string): boolean =>
  pathname === ROUTES.listings.index || listingAt(pathname) !== undefined;

/** The panels an address names: the listing whose own address it is, or those of its `?p=`. */
export function stackAt(pathname: string, p: string | null): PanelStack {
  const id = listingAt(pathname);
  if (id) return { v: 1, entries: [{ kind: "listing", id, view: "summary" }] };
  const read = g1Codec.deserialize(p ?? "");
  return read.ok ? read.value : EMPTY_STACK;
}

/** The address of these panels on the page now at `at`. One listing alone on the map is at its own address. */
export function addressOf(at: Pick<Location, "pathname" | "search">, stack: PanelStack): string {
  const params = new URLSearchParams(at.search);
  const [first, ...more] = stack.entries;
  const map = isMap(at.pathname);
  const own = map && first?.kind === "listing" && more.length === 0;
  if (first && !own) params.set("p", g1Codec.serialize(stack));
  else params.delete("p");
  const elsewhere = map ? ROUTES.listings.index : at.pathname;
  const path = own ? ROUTES.listings.detail(first.id) : elsewhere;
  const query = params.toString();
  return query ? `${path}?${query}` : path;
}

/** The parcel the panels are about: the last one opened, or that of the building or the sale a link opened by itself. */
export function landOf({ entries: [first, ...rest] }: PanelStack): string | undefined {
  const parcel = [first, ...rest].findLast((entry) => entry?.kind === "parcel");
  if (parcel || !first) return parcel?.id;
  const { kind, id } = first;
  return kind === "building" || kind === "sale" ? OF_PARCEL_PATTERN.exec(id)?.[1] : undefined;
}
