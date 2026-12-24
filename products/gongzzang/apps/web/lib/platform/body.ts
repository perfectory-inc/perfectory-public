/** How many large bodies this server holds at once: eight of 10 MB fit its memory beside the rest of the task. */
const PLACES = 8;
/** The longest a body takes to arrive: 10 MB at 0.35 Mbit/s, under the 0.4 a used-up phone plan is held to. */
const RECEIVE_MS = 240_000;

let free = PLACES;
const waiting: (() => void)[] = [];

/** Runs `work` once it has a place; the next in line waits, none is refused. */
export async function inPlace<T>(work: () => Promise<T>): Promise<T> {
  if (free > 0) free -= 1;
  else await new Promise<void>((go) => waiting.push(go));
  try {
    return await work();
  } finally {
    const next = waiting.shift();
    if (next) next();
    else free += 1;
  }
}

export class BodyRefused extends Error {
  constructor(readonly status: 400 | 408) {
    super(status === 408 ? "the body took too long" : "the body is not of its declared length");
  }
}

/** Reads a body into one buffer of its declared size. Growing one, as `arrayBuffer()` does, holds the body twice. */
export async function readWhole(
  body: ReadableStream<Uint8Array>,
  size: number,
): Promise<Uint8Array<ArrayBuffer>> {
  const held = new Uint8Array(size);
  const reader = body.getReader();
  let late = false;
  const timer = setTimeout(() => {
    late = true;
    void reader.cancel();
  }, RECEIVE_MS);
  try {
    let at = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (at + value.length > size) throw new BodyRefused(400);
      held.set(value, at);
      at += value.length;
    }
    if (late) throw new BodyRefused(408);
    if (at !== size) throw new BodyRefused(400);
    return held;
  } finally {
    clearTimeout(timer);
  }
}

const PIECE = 64 * 1024;

/** The held body as a stream over it: `fetch` copies a buffer it is given, and again for each time it is sent. */
export function streamOf(held: Uint8Array<ArrayBuffer>): ReadableStream<Uint8Array> {
  let at = 0;
  return new ReadableStream({
    pull(out) {
      if (at >= held.length) return out.close();
      out.enqueue(held.subarray(at, at + PIECE));
      at += PIECE;
    },
  });
}
