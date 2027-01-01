import type { QueryClient } from "@tanstack/react-query";

/**
 * 곧 열 것 같은 땅의 답과 판의 코드를 받아 둬요. 한동안 아무도 열지 않은 동네의 땅은 답이 1초 가까이 걸려서, 고르는
 * 사이에 받아요. 묻는 코드도 그때 받고, 못 받은 것은 판이 다시 물어요.
 */
export function parcelAhead(client: QueryClient, name: string): void {
  for (const ahead of [
    import("@/lib/parcels/parcel").then(({ parcelQuery }) =>
      client.prefetchQuery(parcelQuery(name)),
    ),
    import("./parcel-panel"),
    import("@/features/parcel/fact-words"),
  ]) {
    ahead.catch(() => {});
  }
}
