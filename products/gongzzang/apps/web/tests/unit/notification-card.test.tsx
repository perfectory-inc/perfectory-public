/**
 * A notification says what was decided and leads where the member can act: only a listing everyone sees is opened as a
 * visitor sees it, an owner's rejected or taken-down one where they edit it.
 */

import { render } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { describe, expect, it } from "vitest";

import { NotificationCard } from "@/components/notifications/notification-card";
import koMessages from "@/lib/i18n/ko.json";
import listingMessages from "@/lib/i18n/messages/listings.ko.json";
import { REPORT_REASONS } from "@/lib/listings/report";

const DETAIL = "/listings/l-1";
const EDIT = "/listings/l-1/edit";

function show(
  kind: string,
  detail: unknown,
  target: object = { target_kind: "listing", target_id: "l-1", listing_id: "l-1" },
): { text: string; href: string | null } {
  const { container } = render(
    <NextIntlClientProvider locale="ko" messages={{ ...koMessages, ...listingMessages }}>
      <NotificationCard
        notification={{
          id: "n-1",
          kind,
          payload: { ...target, detail },
          read_at: null,
          created_at: "2026-01-02T00:00:00Z",
        }}
      />
    </NextIntlClientProvider>,
  );
  return {
    text: container.textContent ?? "",
    href: container.querySelector("a")?.getAttribute("href") ?? null,
  };
}

describe("a notification", () => {
  it.each([
    ["listing_approved", { visibility: "public" }, "지금 공개 범위는 전체 공개예요", DETAIL],
    ["listing_approved", { visibility: "private" }, "지금 공개 범위는 비공개예요", EDIT],
    ["listing_rejected", { still_shown: false }, "고쳐서 다시 요청할 수 있어요", EDIT],
    ["listing_rejected", { still_shown: true }, "지금 공개된 내용은 그대로예요", EDIT],
    ["listing_report_decided", { outcome: "taken_down" }, "확인해서 매물을 내렸어요", null],
    ["listing_report_decided", { outcome: "already_down" }, "이미 내려가 있어요", null],
    ["listing_report_decided", { outcome: "no_problem" }, "문제를 찾지 못했어요", DETAIL],
    ["listing_report_decided", { outcome: "acted" }, "필요한 조치를 했어요", DETAIL],
    ["listing_taken_down", { reason: "wrong_price" }, "신고 사유: 가격이 달라요", EDIT],
    ["listing_warned", { reason: "wrong_price" }, "금액을 확인해 주세요", EDIT],
    ["posting_restricted", { until: "2099-01-01T00:00:00+00:00" }, "2099년 1월 1일까지", null],
    ["business_taken_over", { verified_by: "nts" }, "국세청 확인으로", null],
    ["business_taken_over", { verified_by: "staff" }, "직원이 그분의 서류를 확인했어요", null],
    ["business_number_merged", null, "본점 사업자등록증으로", "/me/business"],
    ["business_claim_approved", null, "직원이 서류를 확인했어요", "/me/business"],
    ["business_claim_approved", { verified_by: "roster" }, "명부에 올라", "/me/business"],
    [
      "business_claim_refused",
      { verified_by: "roster" },
      "명부에서 확인하지 못했어요",
      "/me/business",
    ],
    ["business_claim_refused", null, "인증할 수 없었어요", "/me/business"],
    ["deal_request_received", null, "담당자가 조건을 보고 전화해요", null],
    ["deal_request_new", null, "새 의뢰가 들어왔어요", null],
    ["deal_listing_sent", null, "담당자가 매물을 보냈어요", null],
    ["deal_answered", null, "보낸 매물에 답이 왔어요", null],
    ["deal_must_agree_again", null, "다시 동의하면 이어서 찾아요", null],
    ["deal_seller_refused", null, "파는 분이 직접 연락만 받아요", null],
    ["listing_entrusted", null, "앞서 직접 나눈 대화는 넘어가지 않고", EDIT],
    ["listing_given_back", { still_shown: true }, "직거래 매물로 다시 보여요", EDIT],
    ["listing_given_back", { still_shown: false, in_review: true }, "바뀌어 검토하고 있어요", EDIT],
    ["listing_given_back", { still_shown: false }, "내려 둔 채로 돌아왔어요", EDIT],
    ["deal_seller_withdrew", null, "중개 계약은 끝나는 날까지 이어져요", null],
    ["deal_lead_new", null, "우리 사무소의 매물을 제안할 수 있어요", null],
    ["deal_proposed", null, "지역 중개사가 매물을 제안했어요", null],
    ["deal_proposal_sent", null, "담당자가 연락해요", null],
    ["deal_still_looking", null, "아직 찾는다고 알려 주시면", null],
    ["listing_asked", null, "그대로면 매물을 열어", EDIT],
    ["listing_lapsed", null, "바로 다시 보여요", EDIT],
    ["listing_removed", { told: "사진이 다른 땅이에요" }, "까닭: 사진이 다른 땅이에요", EDIT],
    ["listing_removed", null, "매물을 열어 확인해 주세요", EDIT],
    ["listing_restored", { still_shown: true }, "내리기 전 모습 그대로", EDIT],
    ["listing_restored", { still_shown: false, in_review: true }, "검토하고 있어요", EDIT],
    ["posting_restriction_lifted", null, "매물 올리기를 풀었어요", null],
    ["conversation_message", null, "새 글이 왔어요", null],
  ])("%s %j", (kind, detail, words, href) => {
    const shown = show(kind, detail);
    expect(shown.text).toContain(words);
    expect(shown.href).toBe(href);
  });

  it("to an office is of all the listings asked of that day, and leads to them", () => {
    const office = { target_kind: "brokerage", target_id: "o-1" };
    expect(show("listing_asked", { count: 3 }, office)).toEqual({
      text: expect.stringContaining("매물 3개를 아직"),
      href: "/me/listings",
    });
    expect(show("listing_lapsed", { count: 2 }, office).text).toContain("매물 2개가 안 보여요");
  });

  it("from before it said what was decided claims nothing it does not know", () => {
    expect(show("listing_approved", null).text).toContain("검토가 끝났어요.");
    expect(show("business_taken_over", undefined).text).not.toContain("국세청");
    expect(show("listing_warned", { reason: "a_new_reason" }).text).toContain("매물 내용을 확인");
  });

  it("has words for every reason a listing is reported for", () => {
    for (const { code } of REPORT_REASONS) {
      expect(koMessages.notifications.warned.reason).toHaveProperty(code);
    }
  });
});
