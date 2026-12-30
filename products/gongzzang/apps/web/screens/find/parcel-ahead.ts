import type { QueryClient } from "@tanstack/react-query";

/** 땅의 문서를 판보다 먼저 물어요. 묻는 코드는 그때 받고, 못 받으면 판이 다시 물어요. */
export const documentAhead = (client: QueryClient, pnu: string): Promise<void> =>
  import("@/lib/api/parcels")
    .then(({ parcelQuery }) => client.prefetchQuery(parcelQuery(pnu)))
    .catch(() => {});

/**
 * 곧 열 것 같은 땅의 문서와 판의 코드를 받아 둬요. 한동안 아무도 열지 않은 동네의 땅은 문서가 1초 가까이 걸려서,
 * 고르는 사이에 받아요.
 */
export function parcelAhead(client: QueryClient, pnu: string): void {
  void documentAhead(client, pnu);
  for (const code of [import("./parcel-panel"), import("@/features/parcel/fact-words")]) {
    code.catch(() => {});
  }
}
