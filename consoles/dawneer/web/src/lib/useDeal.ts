import { toast } from "@perfectory/ui";
import { useQueryClient } from "@tanstack/react-query";

import { PlatformError } from "@perfectory/platform";
import { entrustListing } from "@perfectory/platform/listing";
import { recordDealStep, sendDealListing, type DealWork, type StaffDealRequest } from "@perfectory/platform/member";
import { staffDealRequestOptions } from "@perfectory/platform/member/query";
import { useRead } from "@perfectory/ui/read";
import type { SessionInfo } from "../api/session";
import { once, readAgain, readNow } from "./asks";

export type EntrustListing = (seen: StaffDealRequest, runs: { from: string; to: string }, said: string) => Promise<void>;
/** What to say once an act is done, by itself or from the request as it left it; nothing when the screen shows it. */
type Said = string | ((now: StaffDealRequest) => string | undefined);
export type RecordWork = (seen: StaffDealRequest, what: DealWork, said: Said, memo?: string) => Promise<void>;

/** One request, and what the person who opened it may do with it. */
export function useDeal(requestId: string, me: SessionInfo) {
  const queries = useQueryClient();
  const path = { request_id: requestId };
  const asked = staffDealRequestOptions({ path });
  const { queryKey } = asked;
  const deal = useRead(asked);

  /** Does an act and shows the request as it left it; one refused reads the request again, for it is not what was seen. */
  const act = async (doing: Promise<StaffDealRequest>, said: Said): Promise<void> => {
    try {
      const now = await doing;
      queries.setQueryData(queryKey, now);
      const words = typeof said === "string" ? said : said(now);
      if (words) toast(words);
    } catch (error) {
      if (error instanceof PlatformError && error.status < 500) await queries.invalidateQueries({ queryKey });
      throw error;
    } finally {
      void readAgain(queries, "staffDealRequests", "staffDealCandidates");
    }
  };

  const now = readNow(deal);
  return {
    deal,
    /** Only an agent of the brokerage acts, and only while the request is open and does not rest. */
    acts: me.can.includes("recordDealStep") && now !== undefined && now.status !== "ended" && !now.resting,
    record: ((seen, what, said, memo) => {
      const ask = { path, body: { what, ...(memo && { memo }) } };
      const seenAs = { "If-Match": `"${seen.version}"` };
      return act(once(["step", ask, seenAs], (key) => recordDealStep({ ...ask, headers: { ...seenAs, "Idempotency-Key": key } })), said);
    }) satisfies RecordWork,
    /** The listing service's own act: the request is read again after it, done or refused. */
    entrust: (async (seen, { from, to }, said) => {
      if (!seen.listing_id || seen.listing_version === null) return;
      try {
        await entrustListing({
          path: { listing_id: seen.listing_id },
          headers: { "If-Match": `"${seen.listing_version}"` },
          body: { request_id: requestId, contract_starts_on: from, contract_ends_on: to },
        });
        toast(said);
      } finally {
        await readAgain(queries, "staffDealRequest", "staffDealRequests", "staffListingsUnderContract");
      }
    }) satisfies EntrustListing,
    send: (listing_id: string) => {
      const ask = { path, body: { listing_id } };
      return act(once(["send", ask], (key) => sendDealListing({ ...ask, headers: { "Idempotency-Key": key } })), "매물을 보냈습니다");
    },
  };
}
