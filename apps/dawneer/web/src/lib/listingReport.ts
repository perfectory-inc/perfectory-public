// What the report screens say: the listing contract's reasons and decisions (x-listing.report) in its words, as
// scripts/catalog/declared_definitions.py writes them into listing-report.json.
import type { ListingDecision, ListingState } from "../api/client";
import vocabulary from "./listing-report.json";

/** A decision's name, as the contract lists them. */
export type ReportDecision = "dismiss" | "take_down" | "warn" | "restrict";
type Restrict = (typeof vocabulary.decisions)[number] & { days?: number[] };

/** A report's reason, in the contract's words. */
export const reasonText = (code: string): string =>
  vocabulary.reasons.find((reason) => reason.code === code)?.label ?? code;

export const DECISION_LABEL = Object.fromEntries(
  vocabulary.decisions.map((decision) => [decision.decision, decision.label]),
) as Record<ReportDecision, string>;

/** A decision that was made, in the contract's words. */
export const decisionText = (name: string): string => DECISION_LABEL[name as ReportDecision] ?? name;

/** How long a restriction may last, the contract's days. */
export const RESTRICT_DAYS = ((vocabulary.decisions as Restrict[]).find((decision) => decision.decision === "restrict")
  ?.days ?? []) as readonly number[];

/** A decision's request on the case seen as `fingerprint`: a note unless it dismisses, and days only when it restricts. */
export function decisionRequest(
  fingerprint: string,
  reportId: string,
  decision: ReportDecision,
  note: string,
  days: number,
): ListingDecision {
  return {
    fingerprint,
    note: note.trim() || null,
    decision: { action: "decide_report", report_id: reportId, decision, days: decision === "restrict" ? days : null },
  };
}

/** What a take-down does to the listing: once out, it ends for good. */
function takeDown(state: ListingState | undefined): string {
  if (!state) return "매물이 이미 지워져 내릴 것이 없습니다.";
  if (state.publication === "published") return "매물이 바로 내려가고, 올린 쪽도 직원도 다시 올릴 수 없습니다.";
  if (state.closed_reason === "reported") return "이미 신고로 내려간 매물이라 바뀌는 것이 없습니다.";
  if (state.publication === "closed") return "매물은 이미 내려가 있습니다. 이제 올린 쪽도 다시 올릴 수 없습니다.";
  return "공개된 적이 없는 매물이라 내릴 것이 없습니다.";
}

/** What pressing the decision does, as the listing and member services do it. */
export function decisionEffects(decision: ReportDecision, days: number, state: ListingState | undefined): string[] {
  const once = "결정은 한 번만 하고 바꿀 수 없습니다.";
  const reporter = "신고한 회원에게만 처리됐다는 알림이 갑니다.";
  if (decision === "dismiss") return ["매물과 매물을 올린 회원에게 바뀌는 것이 없습니다.", reporter, once];
  if (decision === "take_down" && state?.publication !== "published") return [takeDown(state), reporter, once];
  const what = {
    take_down: takeDown(state),
    warn: "매물은 그대로 보입니다.",
    restrict: `매물을 올린 회원과, 그 사무소나 사업자가 ${days}일 동안 새 매물을 올리지 못합니다. 이미 올린 매물은 그대로 보입니다.`,
  }[decision];
  const told = {
    take_down: "매물이 내려갔다",
    warn: "경고를 받았다",
    restrict: "새 매물 올리기가 제한됐다",
  }[decision];
  return [what, `신고한 회원에게 처리됐다는 알림이, 매물을 올린 회원에게 ${told}는 알림이 갑니다.`, once];
}

/** What a decision came to, read from the service's answer: a take-down that closed nothing says so. */
export function decisionOutcome(
  decision: ReportDecision,
  before: ListingState | undefined,
  after: ListingState | undefined,
): string {
  if (decision !== "take_down") return `「${DECISION_LABEL[decision]}」 결정을 기록했습니다.`;
  if (before?.publication === "published" && after?.publication === "closed") return "매물을 내렸습니다.";
  return "결정은 기록했지만 이번에 내려간 매물은 없습니다. 공개 중인 매물이 아니었습니다.";
}
