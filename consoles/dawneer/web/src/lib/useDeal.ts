import { toast } from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { ApiError, type DawneerClient, type Deal, type DealWork, type SessionInfo } from "../api/client";

export type RecordWork = (seen: Deal, what: DealWork, said: string, memo?: string) => Promise<void>;

/** One request, and what the person who opened it may do with it. */
export function useDeal(client: DawneerClient, requestId: string, me: SessionInfo) {
  const queries = useQueryClient();
  const key = ["deal", requestId];
  const deal = useQuery({ queryKey: key, queryFn: () => client.deal(requestId) });

  /** Does an act and shows the request as it left it; one refused reads the request again, for it is not what was seen. */
  const act = async (doing: Promise<Deal>, said: string): Promise<void> => {
    try {
      queries.setQueryData(key, await doing);
      toast(said);
    } catch (error) {
      if (error instanceof ApiError && error.status < 500) await queries.invalidateQueries({ queryKey: key });
      throw error;
    } finally {
      void queries.invalidateQueries({ queryKey: ["deals"] });
      void queries.invalidateQueries({ queryKey: ["deal-candidates", requestId] });
    }
  };

  return {
    deal,
    /** Only an agent of the brokerage acts, and only while the request is open. */
    acts: me.roles.includes("DealAgent") && deal.data !== undefined && deal.data.status !== "ended",
    record: ((seen, what, said, memo) => act(client.recordDealStep(requestId, seen.version, what, memo), said)) satisfies RecordWork,
    send: (listingId: string) => act(client.sendDealListing(requestId, listingId), "매물을 보냈습니다"),
  };
}
