import { heldFile } from "@perfectory/edge-worker/held-file";
import connectionContract from "../../../../config/r2-connections.contract.json";

export const closedPolicy = connectionContract.public_closing;

/// What is not served now (contract `public_closing`): one private file, which the closing lane alone writes.
export interface Closed {
  /// Raised by every write.
  revision: number;
  /// Public files, by the hash that is their name.
  files: ReadonlySet<string>;
  /// Whole lanes.
  lanes: ReadonlySet<string>;
  /// Places whose document is closed until it is opened by name, by lane.
  documents: ReadonlyMap<string, ReadonlySet<string>>;
  /// Places whose document names a closed case, by lane, with the revision that closed it.
  caseDocuments: ReadonlyMap<string, ReadonlyMap<string, number>>;
}

const NOTHING: Closed = { revision: 0, files: new Set(), lanes: new Set(), documents: new Map(), caseDocuments: new Map() };

function unreadable(): never {
  throw new Error("the closed file is not one this Worker reads");
}

function texts(value: unknown): ReadonlySet<string> {
  return Array.isArray(value) && value.every((each) => typeof each === "string") ? new Set(value) : unreadable();
}

function byName<T>(value: unknown, read: (of: unknown) => T): ReadonlyMap<string, T> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return unreadable();
  return new Map(Object.entries(value).map(([name, of]) => [name, read(of)]));
}

function revisionOf(value: unknown): number {
  return typeof value === "number" && Number.isSafeInteger(value) ? value : unreadable();
}

function parsed(text: string): Closed | null {
  const file = JSON.parse(text) as Record<string, unknown> | null;
  if (file === null) return null;
  if (file.schema_version !== closedPolicy.schema_version) return unreadable();
  return {
    revision: revisionOf(file.revision),
    files: texts(file.files),
    lanes: texts(file.lanes),
    documents: byName(file.documents, texts),
    caseDocuments: byName(file.case_documents, (places) => byName(places, revisionOf)),
  };
}

export const closedFile = heldFile("closed", closedPolicy.hold_seconds, parsed);

export { NOTHING as NOTHING_CLOSED };

/// The places of `lane` whose document is not served from packs that leave out every case closed up to revision
/// `leftOut`: a bake that found none of those cases in what it baked opens the places they closed, by saying so in its
/// list, and a step back to an older list closes them again.
export function closedPlaces(closed: Closed, lane: string, leftOut: number): ReadonlySet<string> {
  const cases = [...(closed.caseDocuments.get(lane) ?? [])].filter(([, revision]) => revision > leftOut);
  return new Set([...(closed.documents.get(lane) ?? []), ...cases.map(([place]) => place)]);
}
