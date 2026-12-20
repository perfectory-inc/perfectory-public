/**
 * A member's listing writes. `POST /listings` goes through gongzzang-api, which passes it to the platform listing
 * service with the member's own sign-in token; a refusal comes back as ky's `HTTPError` with the platform's
 * `{ detail }` body.
 */

import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import {
  type CreateListingFormValues,
  type CreateListingResponse,
  CreateListingResponseSchema,
  createListingBody,
} from "@/lib/listings/schema";

/** A new draft (`POST /listings`): the form's values as the listing contract's fields. */
export async function createListing(
  values: CreateListingFormValues,
): Promise<CreateListingResponse> {
  const json = await apiProxyClient.listingsCollectionCreate.postJson<unknown>({
    json: createListingBody(values),
  });
  return CreateListingResponseSchema.parse(json);
}
