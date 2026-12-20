/**
 * A member's report of someone's published listing (`POST /listings/{id}/reports`), passed to the platform listing
 * service, which keeps it for a reviewer's one decision. The reasons are the listing contract's (`x-listing.report`).
 */

import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { operations } from "@/lib/api/foundation-listing.generated";
import vocabulary from "./listing-report.json";

export type ReportBody = operations["reportListing"]["requestBody"]["content"]["application/json"];
export type ReportReason = ReportBody["reason"];

/** The contract's reasons in its order, each with the words the form shows (generated from `x-listing.report`). */
export const REPORT_REASONS = vocabulary.reasons as readonly {
  code: ReportReason;
  label: string;
}[];

/** The memo's limit, the contract's `memo_max_chars`. */
export const REPORT_MEMO_MAX = vocabulary.memo_max_chars;

export function reportListing(listingId: string, body: ReportBody): Promise<unknown> {
  return apiProxyClient.listingReport.postJson<unknown>({ id: listingId }, { json: body });
}
