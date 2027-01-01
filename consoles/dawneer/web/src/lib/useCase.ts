// One listing's case, for the review of it and for each report of it.
import { decideListingCase, type ListingCase, type NewDecision } from "@perfectory/platform/listing";
import { staffListingCaseOptions } from "@perfectory/platform/listing/query";
import { useRead } from "@perfectory/ui/read";
import { useQueryClient } from "@tanstack/react-query";
import { readAgain } from "./asks";

export type DecideCase = (decision: NewDecision) => Promise<ListingCase>;

/** The case, and deciding on it as it was seen. */
export function useCase(listingId: string) {
  const queries = useQueryClient();
  const path = { listing_id: listingId };
  const asked = staffListingCaseOptions({ path });
  const { queryKey } = asked;
  const again = () => void queries.invalidateQueries({ queryKey });
  return {
    read: useRead(asked),
    again,
    decide: (async (decision) => {
      try {
        const { data } = await decideListingCase({ path, body: decision });
        queries.setQueryData(queryKey, data);
        void readAgain(queries, "staffListings", "staffReports");
        return data;
      } catch (error) {
        // What was seen may be no longer how it stands: it is read again under the refusal.
        again();
        throw error;
      }
    }) satisfies DecideCase,
  };
}
