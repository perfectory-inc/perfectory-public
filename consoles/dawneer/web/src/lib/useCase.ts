// One listing's case, for the review of it and for each report of it.
import { decideListingCase, type ListingCase, type NewDecision } from "@perfectory/platform/listing";
import { staffListingCaseOptions } from "@perfectory/platform/listing/query";
import { useRead } from "@perfectory/ui/read";
import { useQueryClient } from "@tanstack/react-query";
import { readAgain } from "./asks";
import { type Act, act } from "./send";

/** Decides on the case; `done` is told how the decision left it. */
export type DecideCase = (decision: NewDecision, done: (now: ListingCase) => unknown) => Act;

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
    decide: ((decision, done) =>
      act(
        decideListingCase,
        { path, body: decision },
        {
          done: (now) => {
            queries.setQueryData(queryKey, now);
            void readAgain(queries, "staffListings", "staffReports");
            return done(now);
          },
          // What was seen may be no longer how it stands: it is read again under the refusal.
          refused: again,
        },
      )) satisfies DecideCase,
  };
}
