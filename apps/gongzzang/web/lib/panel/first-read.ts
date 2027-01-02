import { type DehydratedState, dehydrate, QueryClient } from "@tanstack/react-query";
import { cache } from "react";
import { fetchListing, listingPanelKey } from "@/lib/listings/platform";
import { listingClient } from "@/lib/platform/server";
import { stackAt } from "./codec";
import type { PanelStackEntry } from "./types";

/** 이 화면을 연 사람이 보는 매물. 제목과 판이 한 번 읽은 것을 같이 써요. */
export const listingOf = cache(async (id: string) =>
  fetchListing(id, undefined, { client: await listingClient() }),
);

/** 서버가 먼저 읽는 판과, 그 판이 맨 먼저 읽는 것. 다른 판은 브라우저가 읽어요. */
const reads = ({ kind, id, view }: PanelStackEntry) =>
  kind === "listing" && view === "summary"
    ? { queryKey: listingPanelKey(id), queryFn: () => listingOf(id) }
    : undefined;

/** 이만큼 기다려도 안 오면(ms) 브라우저가 읽어요. 서버가 아직 보내는 판은 닫는 단추도 눌리지 않아요. */
const SOON = 3_000;

export interface FirstRead {
  readonly of: PanelStackEntry;
  readonly state: Promise<DehydratedState>;
}

/** 이 주소(`HERE_HEADER`)가 연 판이 맨 먼저 읽는 것. 화면은 먼저 나가고, 그 판만 이것을 기다려요. */
export function firstRead(here: string): FirstRead | null {
  const [pathname = ""] = here.split("?");
  const p = new URLSearchParams(here.slice(pathname.length)).get("p");
  const of = stackAt(pathname, p).entries.at(-1);
  const read = of && reads(of);
  if (!read) return null;
  const client = new QueryClient();
  const state = new Promise<void>((go) => {
    const late = setTimeout(go, SOON);
    void client.prefetchQuery(read).then(() => {
      clearTimeout(late);
      go();
    });
  }).then(() => dehydrate(client));
  return { of, state };
}
