/**
 * A member's report of someone's published listing (`POST /listings/{id}/reports`), passed to the platform listing
 * service, which keeps it for a reviewer's one decision. The reasons are the listing contract's (`x-listing.report`).
 */

import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { operations } from "@/lib/api/foundation-listing.generated";

export type ReportBody = operations["reportListing"]["requestBody"]["content"]["application/json"];
export type ReportReason = ReportBody["reason"];

// Every reason of the contract once, in its order: a reason the contract adds fails the type check here.
const ORDER = {
  fake_listing: 0,
  already_traded: 1,
  wrong_price: 2,
  wrong_location: 3,
  wrong_details: 4,
  wrong_lister: 5,
  inappropriate_content: 6,
  other: 7,
} as const satisfies Record<ReportReason, number>;
export const REPORT_REASONS = Object.keys(ORDER) as ReportReason[];

/** The memo's limit, the contract's `memo_max_chars`. */
export const REPORT_MEMO_MAX = 1000;

export function reportListing(listingId: string, body: ReportBody): Promise<unknown> {
  return apiProxyClient.listingReport.postJson<unknown>({ id: listingId }, { json: body });
}
