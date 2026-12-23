// What the report screens say: the listing contract's reasons and decisions (x-listing.report) in its words, as
// scripts/catalog/declared_definitions.py writes them into listing-report.json.
import type { ListingReport, ReportDecision, ReviewReport } from "../api/client";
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

type Status = NonNullable<ReviewReport["listing"]>["status"];

/** What a take-down does to the listing's newest version, which is the only one the service closes: closing it, or
 * nothing when it is not up (an earlier version may still be, while the newest is a draft or in review). */
function takeDown(status: Status | undefined): string {
  if (status === undefined) return "매물이 이미 지워져 내릴 것이 없습니다.";
  if (status === "published" || status === "paused") return "매물이 바로 내려가고, 직원이 다시 올릴 수 없습니다.";
  if (status === "closed") return "매물이 이미 내려가 있어 바뀌는 것이 없습니다.";
  return "마지막 판이 게시 중이 아니라 매물이 내려가지 않습니다. 앞서 게시한 판이 있으면 손님에게 계속 보입니다.";
}

/** What pressing the decision does, as the listing and member services do it. */
export function decisionEffects(
  decision: ReportDecision["decision"],
  days: RestrictDays,
  status: Status | undefined,
): string[] {
  const once = "결정은 한 번만 하고 바꿀 수 없습니다.";
  if (decision === "dismiss")
    return ["매물과 소유자에게 바뀌는 것이 없습니다.", "신고한 회원에게만 처리됐다는 알림이 갑니다.", once];
  const what = {
    take_down: takeDown(status),
    warn: "매물은 그대로 보입니다.",
    restrict: `소유자와, 이 매물을 올린 사무소나 사업자가 ${days}일 동안 새 매물을 올리지 못합니다. 이미 올린 매물은 그대로 보입니다.`,
  }[decision];
  const told = {
    take_down: "매물이 내려갔다",
    warn: "경고를 받았다",
    restrict: "게시가 제한됐다",
  }[decision];
  return [what, `신고한 회원에게 처리됐다는 알림이, 소유자에게 ${told}는 알림이 갑니다.`, once];
}

/** What a decision came to, read from the service's answer: a take-down that closed nothing says so. */
export function decisionOutcome(
  decision: ReportDecision["decision"],
  before: Status | undefined,
  after: Status | undefined,
): string {
  if (decision !== "take_down") return `${DECISION_LABEL[decision]}(으)로 기록했습니다.`;
  if (after === "closed" && before !== "closed") return "매물을 내렸습니다.";
  return `결정은 기록했지만 이번에 내려간 매물은 없습니다. ${after === "closed" || after === undefined ? "이미 내려가 있었습니다." : "마지막 판이 게시 중이 아니었습니다. 앞서 게시한 판이 아직 보이는지 매물에서 확인해 주세요."}`;
}
