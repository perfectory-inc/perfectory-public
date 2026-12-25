/**
 * A member's report of someone's published listing (`POST /listings/{id}/reports`): the platform's listing service keeps
 * it for a reviewer's one decision. The reasons are the listing contract's (`x-listing.report`).
 */

import { type NewReport, reportListing as report } from "@perfectory/platform/listing";
import vocabulary from "./listing-report.json";

export type ReportBody = NewReport;
export type ReportReason = ReportBody["reason"];

/** The contract's reasons in its order, each with the words the form shows (generated from `x-listing.report`). */
export const REPORT_REASONS = vocabulary.reasons as readonly {
  code: ReportReason;
  label: string;
}[];

/** The memo's limit, the contract's `memo_max_chars`. */
export const REPORT_MEMO_MAX = vocabulary.memo_max_chars;

export const reportListing = (listing_id: string, body: ReportBody): Promise<unknown> =>
  report({ path: { listing_id }, body });
