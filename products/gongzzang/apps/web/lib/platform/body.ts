/** How many large bodies this server holds at once: eight of 10 MB fit its memory beside the rest of the task. */
const PLACES = 8;
/** How many of them one person holds, so nobody's files keep everyone else's waiting. */
const EACH = 4;
/** The longest a body takes to arrive: 10 MB at 0.35 Mbit/s, under the 0.4 a used-up phone plan is held to. */
const RECEIVE_MS = 240_000;

/** Who holds each place taken. */
const holding: string[] = [];
let line: { readonly who: string; readonly go: () => void }[] = [];

const mayHold = (who: string) =>
  holding.length < PLACES && holding.filter((each) => each === who).length < EACH;

function giveBack(who: string): void {
  holding.splice(holding.indexOf(who), 1);
  const next = line.find((each) => mayHold(each.who));
  if (!next) return;
  line = line.filter((each) => each !== next);
  holding.push(next.who);
  next.go();
}

/** Runs `work` once `who` has a place. The rest wait in line, none is refused; one who has gone (`gone`) leaves it. */
export async function inPlace<T>(
  who: string,
  gone: AbortSignal,
  work: () => Promise<T>,
): Promise<T> {
  if (mayHold(who)) holding.push(who);
  else
    await new Promise<void>((go, stop) => {
      const waits = { who, go };
      line.push(waits);
      const leave = () => {
        line = line.filter((each) => each !== waits);
        stop(new BodyRefused(400));
      };
      if (gone.aborted) leave();
      else gone.addEventListener("abort", leave, { once: true });
    });
  try {
    return await work();
  } finally {
    giveBack(who);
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
