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

/**
 * Hears, while the tab is seen, that conversations change: `onNews` is given which one and, when the service sent it along,
 * what it is now, or nothing when any may have. Whether it is heard is the answer; while it is not, the caller asks by
 * itself.
 */
export function useConversationNews<Now>(
  address: string,
  onNews: (conversation?: string, now?: Now) => void,
): boolean {
  const [heard, setHeard] = useState(false);
  const tell = useEffectEvent(onNews);
  useEffect(() => {
    let news: EventSource | undefined;
    let later: ReturnType<typeof setTimeout> | undefined;
    let silent: ReturnType<typeof setTimeout> | undefined;
    // What was heard last. Told it, the service has everything read again only when something was missed since.
    let heardTo = "";
    const stop = () => {
      clearTimeout(later);
      news?.close();
    };
    const deaf = () => {
      clearTimeout(silent);
      setHeard(false);
    };
    // A hidden tab hears nothing, so nothing is read in it that its person has not seen.
    const listen = () => {
      stop();
      if (document.hidden) return deaf();
      news = new EventSource(heardTo ? `${address}?last_event_id=${heardTo}` : address);
      const on = (type: string, does?: (data: string) => void) =>
        news?.addEventListener(type, ({ data, lastEventId }) => {
          heardTo = lastEventId || heardTo;
          clearTimeout(silent);
          silent = setTimeout(() => {
            deaf();
            listen();
          }, SILENT_MS);
          setHeard(true);
          does?.(data);
        });
      on("again", () => tell());
      on("still");
      on("conversation", (data) => {
        const { conversation_id, now } = JSON.parse(data);
        tell(conversation_id, now);
      });
      const comesBackAfter = (wait: number) => {
        stop();
        later = setTimeout(listen, wait);
      };
      on("over", () => comesBackAfter(NEXT_AFTER_MS));
      news.addEventListener("error", () => comesBackAfter(Math.random() * BACK_WITHIN_MS));
    };
    listen();
    document.addEventListener("visibilitychange", listen);
    return () => {
      document.removeEventListener("visibilitychange", listen);
      clearTimeout(silent);
      stop();
    };
  }, [address]);
  return heard;
}
