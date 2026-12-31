import { useEffect, useEffectEvent, useState } from "react";

/** A stream that broke or was refused is opened again within this, each at a moment of its own: a deploy breaks all at once. */
const BACK_WITHIN_MS = 30_000;
/** One that was over by itself is opened again after this. */
const NEXT_AFTER_MS = 1_000;
/**
 * Without a word for this long nothing is heard, whether the stream says it is open or not: each says something every 15
 * seconds. It is longer than coming back takes, so that not all ask by themselves meanwhile.
 */
const SILENT_MS = 40_000;

/** What `stream` says, an event at a time, as our services write it: each field once, on a line of its own. */
async function* told(stream: ReadableStream<Uint8Array>): AsyncGenerator<Record<string, string>> {
  const reader = stream.getReader();
  const words = new TextDecoder();
  let rest = "";
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return;
      const events = (rest + words.decode(value, { stream: true })).split("\n\n");
      rest = events.pop() ?? "";
      for (const event of events) {
        yield Object.fromEntries(
          event.split("\n").map((line) => {
            const [, field = "", said = ""] = /^(\w*): ?(.*)$/.exec(line) ?? [];
            return [field, said];
          }),
        );
      }
    }
  } finally {
    // One that was cut off has nothing left to let go.
    reader.cancel().catch(() => {});
  }
}

/** Gives `hear` what the stream of `answer` says until it ends, or `signal`: whether it said it was over. */
async function follow(
  { ok, body }: Response,
  signal: AbortSignal,
  hear: (event: Record<string, string>) => void,
): Promise<boolean> {
  if (!ok || !body) return false;
  for await (const event of told(body)) {
    if (signal.aborted) return false;
    hear(event);
    if (event.event === "over") return true;
  }
  return false;
}

/**
 * Hears, while the tab is seen, that conversations change: `onNews` is given which one and, when the service sent it along,
 * what it is now, or nothing when any may have. Whether it is heard is the answer; while it is not, the caller asks by
 * itself. `onTyping` is given one whose other side types.
 *
 * `open` asks for the stream (`text/event-stream`) at its address with `since`, a query or nothing, until `signal`. It is not
 * an `EventSource`, which sends no `Authorization`.
 */
export function useConversationNews<Now>(
  open: (since: string, signal: AbortSignal) => Promise<Response>,
  onNews: (conversation?: string, now?: Now) => void,
  onTyping?: (conversation: string) => void,
): boolean {
  const [heard, setHeard] = useState(false);
  const ask = useEffectEvent(open);
  const tell = useEffectEvent(onNews);
  const type = useEffectEvent((conversation: string) => onTyping?.(conversation));
  useEffect(() => {
    let news = new AbortController();
    let later: ReturnType<typeof setTimeout> | undefined;
    let silent: ReturnType<typeof setTimeout> | undefined;
    // What was heard last. Told it, the service has everything read again only when something was missed since.
    let heardTo = "";
    const stop = () => {
      clearTimeout(later);
      news.abort();
    };
    const deaf = () => {
      clearTimeout(silent);
      setHeard(false);
    };
    const hear = ({ event, data = "{}", id }: Record<string, string>) => {
      heardTo = id || heardTo;
      clearTimeout(silent);
      silent = setTimeout(() => {
        deaf();
        void listen();
      }, SILENT_MS);
      setHeard(true);
      if (event === "again") tell();
      const { conversation_id, now } = JSON.parse(data);
      if (event === "conversation") tell(conversation_id, now);
      if (event === "typing") type(conversation_id);
    };
    // A hidden tab hears nothing, so nothing is read in it that its person has not seen.
    const listen = async () => {
      stop();
      if (document.hidden) return deaf();
      news = new AbortController();
      const { signal } = news;
      // Refused or cut off, it is not over: it comes back.
      const over = await ask(heardTo && `?last_event_id=${heardTo}`, signal)
        .then((answer) => follow(answer, signal, hear))
        .catch(() => false);
      if (signal.aborted) return;
      later = setTimeout(listen, over ? NEXT_AFTER_MS : Math.random() * BACK_WITHIN_MS);
    };
    void listen();
    document.addEventListener("visibilitychange", listen);
    return () => {
      document.removeEventListener("visibilitychange", listen);
      clearTimeout(silent);
      stop();
    };
  }, []);
  return heard;
}
