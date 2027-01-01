/**
 * A member's report of someone's published listing (`POST /listings/{id}/reports`): the platform's listing service keeps
 * it for a reviewer's one decision. The reasons are the listing contract's (`x-listing.report`).
 */

import type { NewReport } from "@perfectory/platform/listing";
import type { Once } from "@perfectory/ui/send";
import vocabulary from "./listing-report.json";

export type ReportBody = NewReport;
export type ReportReason = ReportBody["reason"];

/** The contract's reasons in its order, each with the words the form shows (generated from `x-listing.report`). */
export const REPORT_REASONS = vocabulary.reasons as readonly {
  code: ReportReason;
  label: string;
}[];

/** The reason a decision names, or `undefined` for one the contract has no more. */
export const reportReasonOf = (code: string | null | undefined) =>
  REPORT_REASONS.find((each) => each.code === code);

/** What was reported, in the form's words. `other` names nothing its lister could put right, so it is left out. */
export const reportedAs = (codes: readonly (string | null | undefined)[]): string =>
  codes.flatMap((code) => (code === "other" ? [] : (reportReasonOf(code)?.label ?? []))).join(", ");

/** What staff held someone for: the reasons they picked, then what they wrote for `other`. */
export const heldFor = (
  codes: readonly (string | null | undefined)[],
  told: readonly (string | undefined)[],
): string => [reportedAs(codes), ...told].filter(Boolean).join(", ");

/** The memo's limit, the contract's `memo_max_chars`. */
export const REPORT_MEMO_MAX = vocabulary.memo_max_chars;

/** The service's functions come with the first report: the map's page carries this form and calls no other of them. */
export async function reportListing(
  listing_id: string,
  body: ReportBody,
  headers: Once,
): Promise<void> {
  const { reportListing: report } = await import("@perfectory/platform/listing");
  await report({ path: { listing_id }, body, headers });
}
