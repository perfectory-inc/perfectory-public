// apps/web/lib/panel/use-panel-stack.ts
"use client";

import { useSearchParams } from "next/navigation";
import { useCallback, useMemo } from "react";
import { OF_PARCEL_PATTERN } from "@/lib/identity/patterns";
import { g1Codec } from "./codec";
import type { PanelStack, PanelStackEntry } from "./types";
import { EMPTY_STACK, PANEL_DEPTH_MAX } from "./types";

/**
 * The panels the address names (`?p=`); nothing keeps a copy. The browser's own history takes the change: no server has
 * a part in it, and the address the map writes as it moves cannot undo a panel still on its way.
 */
function go(next: PanelStack, how: "pushState" | "replaceState"): void {
  const { pathname, search } = window.location;
  const params = new URLSearchParams(search);
  const serialized = g1Codec.serialize(next);
  if (serialized) params.set("p", serialized);
  else params.delete("p");
  const query = params.toString();
  window.history[how](null, "", query ? `${pathname}?${query}` : pathname);
}

const same = (one: PanelStackEntry | undefined, other: PanelStackEntry) =>
  one?.kind === other.kind && one.id === other.id && one.view === other.view;

export interface UsePanelStackResult {
  stack: PanelStack;
  /** Opens it from the map, the list or the search: what stood open there makes way. */
  open: (entry: PanelStackEntry) => void;
  /** Opens it from inside the panel now on top, which it goes back to. */
  push: (entry: PanelStackEntry) => void;
  pop: () => void;
  /** stack 을 명시적 길이로 자름 (모두 닫을 때 0). */
  truncate: (depth: number) => void;
  /** Calls a parcel by another name wherever the address names it: its panels, its buildings' and its sales'. */
  rename: (from: string, to: string) => void;
}

export function usePanelStack(): UsePanelStackResult {
  const searchParams = useSearchParams();
  const raw = searchParams.get("p");

  const stack = useMemo<PanelStack>(() => {
    if (!raw) return EMPTY_STACK;
    const r = g1Codec.deserialize(raw);
    return r.ok ? r.value : EMPTY_STACK;
  }, [raw]);

  const open = useCallback(
    (entry: PanelStackEntry) => {
      if (stack.entries.length === 1 && same(stack.entries[0], entry)) return;
      go({ v: 1, entries: [entry] }, "pushState");
    },
    [stack],
  );

  const push = useCallback(
    (entry: PanelStackEntry) => {
      if (stack.entries.length >= PANEL_DEPTH_MAX) {
        // 8 = hard limit. Spec § 14 — depth max 8 hard limit (warn at 6).
        // 9th push silently wipes via deserialize round-trip; refuse instead.
        if (process.env.NODE_ENV !== "production") {
          console.warn("[panel] push refused: depth limit reached", { max: PANEL_DEPTH_MAX });
        }
        return;
      }
      // One pressed again must not stack a twin.
      if (same(stack.entries.at(-1), entry)) return;
      const next: PanelStack = { v: 1, entries: [...stack.entries, entry] };
      go(next, "pushState");
    },
    [stack],
  );

  // A panel is let go in place, not by the browser's 뒤로: one opened by a link has nothing of ours behind it.
  const truncate = useCallback(
    (depth: number) =>
      go({ v: 1, entries: stack.entries.slice(0, Math.max(0, depth)) }, "replaceState"),
    [stack],
  );
  const pop = useCallback(() => {
    if (stack.entries.length > 0) truncate(stack.entries.length - 1);
  }, [stack, truncate]);

  const rename = useCallback(
    (from: string, to: string) => {
      const entries = stack.entries.map((entry) =>
        OF_PARCEL_PATTERN.exec(entry.id)?.[1] === from
          ? { ...entry, id: to + entry.id.slice(from.length) }
          : entry,
      );
      go({ v: 1, entries }, "replaceState");
    },
    [stack],
  );

  return { stack, open, push, pop, truncate, rename };
}
