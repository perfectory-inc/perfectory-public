import { toast } from "@perfectory/ui";
import { useQueryClient } from "@tanstack/react-query";

import { PlatformError } from "@perfectory/platform";
import { entrustListing } from "@perfectory/platform/listing";
import { recordDealStep, sendDealListing, type DealWork, type StaffDealRequest } from "@perfectory/platform/member";
import { staffDealRequestOptions } from "@perfectory/platform/member/query";
import { useRead } from "@perfectory/ui/read";
import type { SessionInfo } from "../api/session";
import { readAgain, readNow } from "./asks";
import { type Act, act } from "./send";

export type EntrustListing = (seen: StaffDealRequest, runs: { from: string; to: string }, said: string) => Act | undefined;
/** What to say once an act is done, by itself or from the request as it left it; nothing when the screen shows it. */
type Said = string | ((now: StaffDealRequest) => string | undefined);
export type RecordWork = (seen: StaffDealRequest, what: DealWork, said: Said, memo?: string) => Act;

/** One request, and what the person who opened it may do with it. */
export function useDeal(requestId: string, me: SessionInfo) {
  const queries = useQueryClient();
  const path = { request_id: requestId };
  const asked = staffDealRequestOptions({ path });
  const { queryKey } = asked;
  const deal = useRead(asked);

  /** Shows the request as the act left it; one refused reads the request again, for it is not what was seen. */
  const shown = (said: Said) => ({
    done: (now: StaffDealRequest) => {
      queries.setQueryData(queryKey, now);
      const words = typeof said === "string" ? said : said(now);
      if (words) toast(words);
    },
    refused: async (error: Error) => {
      if (error instanceof PlatformError && error.status < 500) await queries.invalidateQueries({ queryKey });
    },
    reread: () => void readAgain(queries, "staffDealRequests", "staffDealCandidates"),
  });

  const now = readNow(deal);
  return {
    deal,
    /** Only an agent of the brokerage acts, and only while the request is open and does not rest. */
    acts: me.can.includes("recordDealStep") && now !== undefined && now.status !== "ended" && !now.resting,
    record: ((seen, what, said, memo) =>
      act(recordDealStep, { path, headers: { "If-Match": `"${seen.version}"` }, body: { what, ...(memo && { memo }) } }, shown(said))) satisfies RecordWork,
    /** The listing service's own act: the request is read again after it, done or refused. */
    entrust: ((seen, { from, to }, said) => {
      if (!seen.listing_id || seen.listing_version === null) return;
      return act(
        entrustListing,
        {
          path: { listing_id: seen.listing_id },
          headers: { "If-Match": `"${seen.listing_version}"` },
          body: { request_id: requestId, contract_starts_on: from, contract_ends_on: to },
        },
        {
          done: () => toast(said),
          reread: () => readAgain(queries, "staffDealRequest", "staffDealRequests", "staffListingsUnderContract"),
        },
      );
    }) satisfies EntrustListing,
    send: (listing_id: string) => act(sendDealListing, { path, body: { listing_id } }, shown("매물을 보냈습니다")),
  };
}
