// What the report screens say: the listing contract's reasons and decisions (x-listing.report) in its words.
import type { ListingReport, ReportDecision } from "../api/client";

export const REPORT_REASON_LABEL: Record<ListingReport["reason"], string> = {
  fake_listing: "없는 매물·미끼 매물",
  already_traded: "이미 거래된 매물",
  wrong_price: "가격이 달라요",
  wrong_location: "위치가 달라요",
  wrong_details: "면적·층·용도 같은 정보가 달라요",
  wrong_lister: "중개사·사업자 정보가 달라요",
  inappropriate_content: "부적절한 내용",
  other: "기타",
};

export const DECISION_LABEL: Record<ReportDecision["decision"], string> = {
  dismiss: "기각",
  take_down: "매물 내림",
  warn: "경고",
  restrict: "게시 제한",
};

/** How long a restriction may last, the contract's days. */
export const RESTRICT_DAYS = [7, 30, 90] as const satisfies readonly NonNullable<ReportDecision["days"]>[];

/** A decision's request: a note unless it dismisses, and days only when it restricts. */
export function decisionRequest(
  decision: ReportDecision["decision"],
  note: string,
  days: (typeof RESTRICT_DAYS)[number],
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
