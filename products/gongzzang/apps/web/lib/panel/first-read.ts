import { type DehydratedState, dehydrate, QueryClient } from "@tanstack/react-query";
import { cache } from "react";
import { readFind } from "@/lib/listings/address";
import { CAPITAL, listingCountQuery, listingsQuery, saysNoPlace } from "@/lib/listings/asks";
import { fetchListing, listingPanelKey } from "@/lib/listings/platform";
import { parcelQuery } from "@/lib/parcels/parcel";
import { listingClient } from "@/lib/platform/server";
import { ROUTES } from "@/lib/routes";
import { stackAt } from "./codec";
import type { PanelStackEntry } from "./types";

/** 이 화면을 연 사람이 보는 매물. 제목과 판이 한 번 읽은 것을 같이 써요. */
export const listingOf = cache(async (id: string) =>
  fetchListing(id, undefined, { client: await listingClient() }),
);

/** 읽은 것을 어디에 쓰는지: 열린 판, 또는 매물의 목록. */
export type FirstReadOf = PanelStackEntry | "list";

/** 그 가운데 서버가 먼저 읽는 것. 나머지는 브라우저가 읽어요. */
function reads(of: FirstReadOf, asked: URLSearchParams) {
  if (of === "list") {
    const find = readFind(asked);
    // 어디를 볼지 주소가 말하면, 거기서 얼마나 보일지는 화면의 크기를 아는 브라우저가 정해요.
    if (find.layer !== "listing" || !saysNoPlace(find)) return undefined;
    return async (client: QueryClient) => {
      const [here, as] = [{ ...find, box: CAPITAL }, { client: await listingClient() }];
      await Promise.all([
        client.prefetchInfiniteQuery(listingsQuery(here, as)),
        client.prefetchQuery(listingCountQuery(here, as)),
      ]);
    };
  }
  const { kind, id, view } = of;
  if (kind === "parcel") return (client: QueryClient) => client.prefetchQuery(parcelQuery(id));
  if (kind !== "listing" || view !== "summary") return undefined;
  return (client: QueryClient) =>
    client.prefetchQuery({ queryKey: listingPanelKey(id), queryFn: () => listingOf(id) });
}

/** 이만큼 기다려도 안 오면(ms) 브라우저가 읽어요. 서버가 아직 보내는 판은 닫는 단추도 눌리지 않아요. */
const SOON = 3_000;

export interface FirstRead {
  readonly of: FirstReadOf;
  readonly state: Promise<DehydratedState>;
}

/** 이 주소(`HERE_HEADER`)의 화면이 맨 먼저 읽는 것. 화면은 먼저 나가고, 그것을 쓰는 판만 이것을 기다려요. */
export function firstRead(here: string): FirstRead | null {
  const [pathname = ""] = here.split("?");
  const asked = new URLSearchParams(here.slice(pathname.length));
  const opened = stackAt(pathname, asked.get("p")).entries.at(-1);
  const of = opened ?? (pathname === ROUTES.listings.index ? "list" : undefined);
  const read = of && reads(of, asked);
  if (!read) return null;
  const client = new QueryClient();
  const state = new Promise<void>((go) => {
    const late = setTimeout(go, SOON);
    const done = () => {
      clearTimeout(late);
      go();
    };
    // 못 읽은 것은 없는 것이고, 브라우저가 다시 물어요.
    read(client).then(done, done);
  }).then(() => dehydrate(client));
  return { of, state };
}
