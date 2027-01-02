import { toast } from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { ApiError, type DawneerClient, type Deal, type DealWork, type SessionInfo } from "../api/client";

export type EntrustListing = (seen: Deal, runs: { from: string; to: string }, said: string) => Promise<void>;
/** What to say once an act is done, by itself or from the request as it left it; nothing when the screen shows it. */
type Said = string | ((now: Deal) => string | undefined);
export type RecordWork = (seen: Deal, what: DealWork, said: Said, memo?: string) => Promise<void>;

/** One request, and what the person who opened it may do with it. */
export function useDeal(client: DawneerClient, requestId: string, me: SessionInfo) {
  const queries = useQueryClient();
  const key = ["deal", requestId];
  const deal = useQuery({ queryKey: key, queryFn: () => client.deal(requestId) });

  /** Does an act and shows the request as it left it; one refused reads the request again, for it is not what was seen. */
  const act = async (doing: Promise<Deal>, said: Said): Promise<void> => {
    try {
      const now = await doing;
      queries.setQueryData(key, now);
      const words = typeof said === "string" ? said : said(now);
      if (words) toast(words);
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
    /** Only an agent of the brokerage acts, and only while the request is open and does not rest. */
    acts: me.roles.includes("DealAgent") && deal.data !== undefined && deal.data.status !== "ended" && !deal.data.resting,
    record: ((seen, what, said, memo) => act(client.recordDealStep(requestId, seen.version, what, memo), said)) satisfies RecordWork,
    /** The listing service's own act: the request is read again after it, done or refused. */
    entrust: (async (seen, { from, to }, said) => {
      if (!seen.listing_id || seen.listing_version === null) return;
      try {
        await client.entrustListing(seen.listing_id, seen.listing_version, {
          request_id: requestId,
          contract_starts_on: from,
          contract_ends_on: to,
        });
        toast(said);
      } finally {
        await Promise.all([key, ["deals"], ["held"]].map((queryKey) => queries.invalidateQueries({ queryKey })));
      }
    }) satisfies EntrustListing,
    send: (listingId: string) => act(client.sendDealListing(requestId, listingId), "매물을 보냈습니다"),
  };
}
