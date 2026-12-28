// Which edition a door answers from (contract serving_edition): one file names the list each door reads, so a number
// means the same parcel at every door, and all of them change when that file does. Shared by every gateway.
import contract from "../../config/r2-connections.contract.json";

export const editionPolicy = contract.serving_edition;

export interface Edition {
  name: string;
  /// The R2 key of each door's list, by the names of the contract's `files`.
  files: Readonly<Record<string, string>>;
  /// The file as it was read.
  text: string;
}

/// How a Worker reads the file, and where it keeps its colo's copy of it.
export interface EditionSource {
  /// The file's text, or null where there is none.
  read: () => Promise<string | null>;
  copyUrl: string;
  ctx: Pick<ExecutionContext, "waitUntil">;
}

/// What was last read (`null`: there was no file yet), and until when it answers without the file being asked.
interface Held {
  edition: Edition | null;
  until: number;
}

const HELD_UNTIL = "X-Held-Until";
/// The colo keeps the last file well past its hold, for a time R2 does not answer.
const KEPT_SECONDS = 86400;
/// The name goes out in a header.
const NAME = /^[0-9A-Za-z._-]{1,100}$/;
const NO_FILE = "null";

let memory: Held | null = null;

/// Forgets what this isolate holds (tests, to stand for a new isolate).
export function forgetEdition(): void {
  memory = null;
}

function parsed(text: string): Edition | null {
  const file = JSON.parse(text) as Record<string, unknown> | null;
  if (file === null) return null;
  const { schema_version: schema, edition: name, files } = file;
  if (
    schema !== editionPolicy.schema_version ||
    typeof name !== "string" ||
    !NAME.test(name) ||
    typeof files !== "object" ||
    files === null ||
    !Object.values(files).every((key) => typeof key === "string" && key !== "")
  ) {
    throw new Error("the edition file is not one this Worker reads");
  }
  return { name, files: files as Record<string, string>, text };
}

/// What this isolate read last, or its colo, however old: `null` when neither ever did.
export async function heldEdition({ copyUrl }: Pick<EditionSource, "copyUrl">): Promise<Held | null> {
  if (memory !== null && Date.now() < memory.until) return memory;
  const copy = await caches.default.match(copyUrl);
  const until = Number(copy?.headers.get(HELD_UNTIL) ?? 0);
  if (copy !== undefined && until > (memory?.until ?? 0)) {
    try {
      memory = { edition: parsed(await copy.text()), until };
    } catch {
      // The copy of another version of this Worker, of a file this one does not read.
    }
  }
  return memory;
}

/// The edition in service, asked of the file once in the contract's seconds. The last one read stays while the file
/// cannot be read or is gone; it throws only where none was ever read.
export async function servedEdition(source: EditionSource): Promise<Edition | null> {
  const last = await heldEdition(source);
  const now = Date.now();
  if (last !== null && now < last.until) return last.edition;
  const until = now + editionPolicy.hold_seconds * 1000;
  let held: Held;
  try {
    const text = (await source.read()) ?? NO_FILE;
    held = { edition: parsed(text), until };
    if (held.edition === null && last?.edition) throw new Error("the edition file is gone");
    const headers = { "Cache-Control": `max-age=${KEPT_SECONDS}`, [HELD_UNTIL]: String(until) };
    source.ctx.waitUntil(caches.default.put(source.copyUrl, new Response(text, { headers })));
  } catch (error) {
    // Another request of this isolate read it meanwhile.
    if (memory !== null && Date.now() < memory.until) return memory.edition;
    const message = (error instanceof Error ? error.message : String(error)).slice(0, 200);
    console.log(JSON.stringify({ event: "edition_unread", message, in_service: last?.edition?.name ?? null }));
    if (last === null) throw error;
    held = { ...last, until };
  }
  memory = held;
  return held.edition;
}
