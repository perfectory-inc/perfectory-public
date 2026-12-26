import { ROUTES } from "@/lib/routes";

/** What went wrong on a member's screen. The alarms count these names, so a new one is told to their keeper first. */
export const FAULTS = [
  /** A screen or a panel stopped and its apology stands in its place. */
  "page_broken",
  /** Our own code threw where nothing caught it; the screen stands. */
  "uncaught",
  /** No map at all: its program did not come, our key was refused, or its drawing was lost twice. */
  "map_failed",
  "map_layers_missing",
  "map_raster_fallback",
] as const;
export type Fault = (typeof FAULTS)[number];

/** One fault as the browser sends it and the log keeps it: never what a person wrote, their address or their account. */
export interface FaultLine {
  readonly kind: Fault;
  /** The screen's address with every value left out (`SCREENS`). */
  readonly screen: string;
  /** The number the person is shown: Next's own digest when the server threw. */
  readonly number: string;
  /** The web image the tab runs, as the first digits of its digest. */
  readonly release?: string | undefined;
  /** The error's class, and the first place in our files: `chunks/<file>.js:<line>:<column>`. */
  readonly name?: string | undefined;
  readonly at?: string | undefined;
}

export const SHAPE = {
  number: /^\d{1,20}(@E\d{1,6})?$/,
  release: /^[0-9a-f]{12}$/,
  name: /^[A-Za-z]\w{0,59}$/,
  at: /^chunks\/[\w.~/-]{1,120}\.js:\d{1,7}:\d{1,7}$/,
};

const VALUE = "_";
const OTHER = "other";

type Way = string | ((...values: string[]) => string) | { readonly [name: string]: Way };

function shapes(way: Way): string[] {
  if (typeof way === "object") return Object.values(way).flatMap(shapes);
  const address = typeof way === "string" ? way : way(VALUE, VALUE);
  return [address.replace(/\?.*/, "")];
}

/** Every screen of `ROUTES` as `/me/listings/_`, and `other` for an address that is none of them. */
export const SCREENS = [...new Set([...shapes(ROUTES), OTHER])];

export function screenOf(pathname: string): string {
  if (SCREENS.includes(pathname)) return pathname;
  const parts = pathname.split("/");
  const fits = (screen: string) => {
    const own = screen.split("/");
    return (
      own.length === parts.length && own.every((part, at) => part === VALUE || part === parts[at])
    );
  };
  return SCREENS.find(fits) ?? OTHER;
}
