import { useEffect, useEffectEvent, useState } from "react";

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
    // A hidden tab hears nothing, so nothing is read in it that its person has not seen. Each start begins with `again`.
    const listen = () => {
      news?.close();
      setHeard(false);
      if (document.hidden) return;
      news = new EventSource(address);
      // Not its opening: what stands between may hold the news back.
      news.addEventListener("again", () => {
        setHeard(true);
        tell();
      });
      news.addEventListener("conversation", ({ data }) => tell(JSON.parse(data).conversation_id));
      news.addEventListener("error", () => setHeard(false));
    };
    listen();
    document.addEventListener("visibilitychange", listen);
    return () => {
      document.removeEventListener("visibilitychange", listen);
      news?.close();
    };
  }, [address]);
  return heard;
}
