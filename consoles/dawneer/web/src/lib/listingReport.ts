// What the report screens say: the listing contract's reasons and decisions (x-listing.report) in its words, as
// scripts/catalog/declared_definitions.py writes them into listing-report.json.
import type { ListingReport, ReportDecision } from "../api/client";
import vocabulary from "./listing-report.json";

type Restrict = (typeof vocabulary.decisions)[number] & { days?: number[] };

export const REPORT_REASON_LABEL = Object.fromEntries(
  vocabulary.reasons.map((reason) => [reason.code, reason.label]),
) as Record<ListingReport["reason"], string>;

export const DECISION_LABEL = Object.fromEntries(
  vocabulary.decisions.map((decision) => [decision.decision, decision.label]),
) as Record<ReportDecision["decision"], string>;

/** How many days a restriction lasts: one of the contract's. */
export type RestrictDays = NonNullable<ReportDecision["days"]>;

/** How long a restriction may last, the contract's days. */
export const RESTRICT_DAYS = ((vocabulary.decisions as Restrict[]).find((decision) => decision.decision === "restrict")
  ?.days ?? []) as readonly RestrictDays[];

/** A decision's request: a note unless it dismisses, and days only when it restricts. */
export function decisionRequest(
  decision: ReportDecision["decision"],
  note: string,
  days: RestrictDays,
): ReportDecision {
  const trimmed = note.trim();
  return {
    decision,
    note: trimmed === "" ? null : trimmed,
    days: decision === "restrict" ? days : null,
  };
}

/** Whether the reviewer has written what `decision` needs: every decision but dismiss needs a note. */
export function decisionReady(decision: ReportDecision["decision"], note: string): boolean {
  return decision === "dismiss" || note.trim() !== "";
}

/** What a refused report call means to the reviewer, by the listing API's status. */
export function reportRefusal(status: number, fallback: string): string {
  switch (status) {
    case 403:
      return "검토자 역할(Operator·Admin)이 없습니다.";
    case 404:
      return "신고가 없습니다.";
    case 409:
      return "이미 결정된 신고입니다.";
    case 422:
      return "결정에 필요한 메모나 기간이 빠졌습니다.";
    case 503:
      return "매물 API 가 저장소에 닿지 못했습니다. 잠시 뒤 다시 해 주세요.";
    default:
      return fallback;
  }
}
