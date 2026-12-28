import { useRef, useState } from "react";

/** How often one who types says so, at most, and how long it holds once said: over before two more would have come. */
const AGAIN_MS = 3_000;
const HOLDS_MS = 6_000;

/** By conversation, when its other side was last heard to type; one that is not heard again goes by itself. */
export type Typed = ReadonlyMap<string, number>;

/** The conversations whose other side types now, and what is called when one is heard to. */
export function useTyped(): readonly [Typed, (conversation: string) => void] {
  const [typed, setTyped] = useState<Typed>(new Map());
  const hear = (conversation: string) => {
    const at = performance.now();
    setTyped((all) => new Map(all).set(conversation, at));
    setTimeout(
      () =>
        setTyped((all) =>
          all.get(conversation) === at
            ? new Map([...all].filter(([id]) => id !== conversation))
            : all,
        ),
      HOLDS_MS,
    );
  };
  return [typed, hear];
}

/** Whether the other side types, last heard to at `at`: not once a message of theirs came since, the last of which is `theirs`. */
export function useTyping(at: number | undefined, theirs: number | undefined): boolean {
  const [heard, setHeard] = useState({ at, theirs });
  if (heard.at !== at) setHeard({ at, theirs });
  return at !== undefined && heard.theirs === theirs;
}

/** What is called with the text each time its person changes it: it says that they type, and nobody is told when that fails. */
export function useSaysTyping(say: () => Promise<unknown>): (text: string) => void {
  const next = useRef(0);
  return (text) => {
    const now = performance.now();
    if (!text.trim() || now < next.current) return;
    next.current = now + AGAIN_MS;
    say().catch(() => {});
  };
}
