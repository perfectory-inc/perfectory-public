import { createHash } from "node:crypto";

/// An R2 bucket over `objects`, which writes down what it is asked and does not answer for a key in `down`.
export function fakeBucket(objects: Map<string, string | Uint8Array>, asked: string[], down: Set<string>) {
  return {
    async get(key: string, options?: { range?: Headers | { offset: number; length: number } }) {
      asked.push(key);
      if (down.has(key)) throw new Error("synthetic R2 failure");
      const stored = objects.get(key);
      if (stored === undefined) return null;
      const bytes = typeof stored === "string" ? new TextEncoder().encode(stored) : stored;
      const range = options?.range;
      const part = range === undefined || range instanceof Headers ? bytes : bytes.slice(range.offset, range.offset + range.length);
      const etag = createHash("md5").update(bytes).digest("hex");
      return Object.assign(new Response(part), { size: bytes.length, etag, httpEtag: `"${etag}"`, writeHttpMetadata: () => undefined });
    },
  } as unknown as Pick<R2Bucket, "get">;
}

/// The colo's cache, which keeps an answer for its max-age.
export function colo() {
  const kept = new Map<string, { answer: Response; until: number }>();
  const nameOf = (key: string | Request) => (typeof key === "string" ? key : key.url);
  return {
    match: async (key: string | Request) => {
      const found = kept.get(nameOf(key));
      return found !== undefined && Date.now() < found.until ? found.answer.clone() : undefined;
    },
    put: async (key: string | Request, answer: Response) => {
      const age = Number(/max-age=(\d+)/.exec(answer.headers.get("Cache-Control") ?? "")?.[1] ?? 0);
      kept.set(nameOf(key), { answer, until: Date.now() + age * 1000 });
    },
  };
}
