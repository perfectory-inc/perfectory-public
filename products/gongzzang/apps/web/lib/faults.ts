"use client";

import { useEffect, useState } from "react";
import { type Fault, type FaultLine, SHAPE, screenOf } from "@/lib/fault-line";
import { API } from "@/lib/routes";

// Read as the tab opens (instrumentation-client.ts): the last-resort screen draws an <html> of its own without it.
const release = globalThis.document?.documentElement.dataset.release;

const OURS = /\/_next\/static\/(chunks\/[\w.~/-]+?\.js)(?:\?[^\s:)]*)?(:\d+:\d+)/;

const sent = new Map<string, string>();

const fresh = () =>
  String(10_000_000 + ((crypto.getRandomValues(new Uint32Array(1))[0] ?? 0) % 90_000_000));

const shaped = (shape: RegExp, value: unknown) =>
  typeof value === "string" && shape.test(value) ? value : undefined;

function aboutOf(error: unknown) {
  // Anything can be thrown.
  const { name, stack, digest } = (error ?? {}) as Record<string, unknown>;
  const [, file, place] = OURS.exec(String(stack ?? "")) ?? [];
  return {
    name: shaped(SHAPE.name, name),
    at: shaped(SHAPE.at, `${file}${place}`),
    digest: shaped(SHAPE.number, digest),
  };
}

/**
 * Tells the server that a screen went wrong (`/api/faults`), once for the same thing on the same screen, and gives the
 * number to say when asking about it. Whether it arrives changes nothing here, and it never throws.
 */
export function reportFault(kind: Fault, error?: unknown): string | undefined {
  try {
    const { digest, ...about } = aboutOf(error);
    const screen = screenOf(location.pathname);
    const same = JSON.stringify([kind, screen, digest, about]);
    const known = sent.get(same);
    if (known) return known;
    const number = digest ?? fresh();
    sent.set(same, number);
    const line: FaultLine = { kind, screen, number, release, ...about };
    navigator.sendBeacon(API.faults, JSON.stringify(line));
    return number;
  } catch {
    return undefined;
  }
}

/** An error nothing caught, if our own code is in its stack and no browser extension's is. */
export function reportUncaught(error: unknown): void {
  const stack = String((error as Error | undefined)?.stack ?? "");
  if (OURS.test(stack) && !stack.includes("-extension://")) reportFault("uncaught", error);
}

/** For the screen that stands in for a broken one: reports `error` and gives the number to show. */
export function useFault(error: unknown): string | undefined {
  const [number, setNumber] = useState<string>();
  useEffect(() => {
    console.error(error);
    setNumber(reportFault("page_broken", error));
  }, [error]);
  return number;
}
