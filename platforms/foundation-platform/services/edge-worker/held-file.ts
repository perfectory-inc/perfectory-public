// A small R2 file every request of a Worker answers by, held between reads: asked once in its hold by the whole colo,
// and the last one read stays while the file cannot be read or is gone.

/// How a Worker reads the file, and where it keeps its colo's copy of it.
export interface FileSource {
  /// The file's text, or null where there is none.
  read: () => Promise<string | null>;
  copyUrl: string;
  ctx: Pick<ExecutionContext, "waitUntil">;
}

/// What was last read (`null`: there was no file yet), and until when it answers without the file being asked.
export interface Held<T> {
  file: T | null;
  until: number;
}

const HELD_UNTIL = "X-Held-Until";
/// The colo keeps the last file well past its hold, for a time R2 does not answer.
const KEPT_SECONDS = 86400;
const NO_FILE = "null";

/// The file `parse` reads: `null` from the text `null`, and a throw from one this Worker does not read. `name` is what
/// the log says of it.
export function heldFile<T>(name: string, holdSeconds: number, parse: (text: string) => T | null) {
  let memory: Held<T> | null = null;

  /// What this isolate read last, or its colo, however old: `null` when neither ever did.
  async function held({ copyUrl }: Pick<FileSource, "copyUrl">): Promise<Held<T> | null> {
    if (memory !== null && Date.now() < memory.until) return memory;
    const copy = await caches.default.match(copyUrl);
    const until = Number(copy?.headers.get(HELD_UNTIL) ?? 0);
    if (copy !== undefined && until > (memory?.until ?? 0)) {
      try {
        memory = { file: parse(await copy.text()), until };
      } catch {
        // The copy of another version of this Worker, of a file this one does not read.
      }
    }
    return memory;
  }

  /// The file in service. It throws only where none was ever read and it cannot be read now.
  async function served(source: FileSource): Promise<T | null> {
    const last = await held(source);
    const now = Date.now();
    if (last !== null && now < last.until) return last.file;
    const until = now + holdSeconds * 1000;
    let next: Held<T>;
    try {
      const text = (await source.read()) ?? NO_FILE;
      next = { file: parse(text), until };
      if (next.file === null && last?.file) throw new Error(`the ${name} file is gone`);
      const headers = { "Cache-Control": `max-age=${KEPT_SECONDS}`, [HELD_UNTIL]: String(until) };
      source.ctx.waitUntil(caches.default.put(source.copyUrl, new Response(text, { headers })));
    } catch (error) {
      // Another request of this isolate read it meanwhile.
      if (memory !== null && Date.now() < memory.until) return memory.file;
      const message = (error instanceof Error ? error.message : String(error)).slice(0, 200);
      console.log(JSON.stringify({ event: `${name}_unread`, message, ever_read: last !== null }));
      if (last === null) throw error;
      next = { ...last, until };
    }
    memory = next;
    return next.file;
  }

  /// Forgets what this isolate holds (tests, to stand for a new isolate).
  function forget(): void {
    memory = null;
  }

  return { held, served, forget };
}
