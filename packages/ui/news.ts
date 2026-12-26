import { useEffect, useEffectEvent, useState } from "react";

/** A stream that was refused is asked for again after this, up to twice as long, so that not all come back at once. */
const ASKS_AGAIN_MS = 30_000;

/**
 * Hears, while the tab is seen, that conversations change: `onNews` is given which one, or nothing when any may have.
 * Whether it is heard is the answer; while it is not, the caller asks by itself.
 */
export function useConversationNews(
  address: string,
  onNews: (conversation?: string) => void,
): boolean {
  const [heard, setHeard] = useState(false);
  const tell = useEffectEvent(onNews);
  useEffect(() => {
    let news: EventSource | undefined;
    let later: ReturnType<typeof setTimeout> | undefined;
    // A hidden tab hears nothing, so nothing is read in it that its person has not seen. Each start begins with `again`.
    const listen = () => {
      clearTimeout(later);
      news?.close();
      setHeard(false);
      if (document.hidden) return;
      const opened = new EventSource(address);
      news = opened;
      // Not its opening: what stands between may hold the news back.
      news.addEventListener("again", () => {
        setHeard(true);
        tell();
      });
      news.addEventListener("conversation", ({ data }) => tell(JSON.parse(data).conversation_id));
      news.addEventListener("error", () => {
        setHeard(false);
        // The browser takes up a broken stream by itself, but not a refused one.
        if (opened.readyState === EventSource.CLOSED)
          later = setTimeout(listen, ASKS_AGAIN_MS * (1 + Math.random()));
      });
    };
    listen();
    document.addEventListener("visibilitychange", listen);
    return () => {
      document.removeEventListener("visibilitychange", listen);
      clearTimeout(later);
      news?.close();
    };
  }, [address]);
  return heard;
}
