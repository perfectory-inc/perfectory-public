"use client";

import { formatDay } from "@perfectory/korean";
import type { Notification } from "@perfectory/platform/member";
import type { IconName } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { wordOf } from "@/lib/i18n/word-of";
import { useInquiryAddress } from "@/lib/inquiry";
import { heldFor, reportReasonOf } from "@/lib/listings/report";
import { ROUTES } from "@/lib/routes";

type Kind = Notification["kind"];
type Detail = NonNullable<Notification["detail"]>;

const ICONS: Record<Kind, IconName> = {
  listing_approved: "check",
  listing_rejected: "warning",
  listing_report_decided: "flag",
  listing_taken_down: "warning",
  listing_warned: "flag",
  posting_restricted: "lock",
  business_taken_over: "factory",
  business_number_merged: "factory",
  membership_changed: "person",
  business_claim_approved: "factory",
  business_claim_refused: "warning",
  deal_request_received: "search",
  deal_request_new: "search",
  deal_listing_sent: "person",
  deal_answered: "person",
  deal_must_agree_again: "warning",
  deal_seller_refused: "person",
  listing_entrusted: "person",
  listing_given_back: "sell",
  deal_seller_withdrew: "warning",
  deal_lead_new: "search",
  deal_proposed: "send",
  deal_proposal_sent: "send",
  listing_asked: "calendar",
  listing_lapsed: "warning",
  listing_removed: "warning",
  listing_restored: "check",
  posting_restriction_lifted: "check",
  deal_still_looking: "calendar",
  conversation_message: "chat",
  visit_in_a_day: "calendar",
  visit_in_an_hour: "calendar",
};

/** 신고 사유를 말하는 낱말. 「기타」는 말해도 고칠 것을 알 수 없어서 비어요. */
const reasonOf = ({ reason, reasons, told }: Detail) =>
  heldFor(reasons ?? [reason], reasons ? [told] : []);

/** 정해진 것에 따라 글이 갈리는 종류와, 어느 글인지. 없으면 `plain`. */
const CASES: Partial<Record<Kind, (detail: Detail) => string | false | undefined>> = {
  listing_approved: ({ visibility }) => visibility,
  listing_rejected: ({ still_shown }) => still_shown && "stillShown",
  listing_report_decided: ({ outcome }) => outcome,
  listing_taken_down: (detail) => reasonOf(detail) && "why",
  listing_warned: ({ reason }) => reportReasonOf(reason)?.code,
  listing_removed: ({ told }) => told && "told",
  listing_given_back: returned,
  listing_restored: returned,
  membership_changed: ({ place }) => place,
  listing_asked: ({ count }) => count !== undefined && "many",
  listing_lapsed: ({ count }) => count !== undefined && "many",
  // `reason` 만 있는 옛 알림은 신고한 사람이 고른 것이라 막은 이유로 말하지 않아요.
  posting_restricted: (detail) =>
    detail.until && (detail.reasons && reasonOf(detail) ? "why" : "until"),
};

/** 돌아온 매물이 지금 보이는지, 아니면 무엇을 기다리는지. */
function returned({ in_review, still_shown }: Detail): string | false {
  if (in_review) return "inReview";
  return still_shown === false && "waits";
}

/** 같은 종류 안에서 무엇이 정해졌는지: `notifications.said.<종류>` 아래의 어느 글. */
const caseOf = (kind: Kind, detail: Detail): string =>
  CASES[kind]?.(detail) || detail.verified_by || "plain";

/** 알림 하나의 그림, 제목, 무엇이 정해졌는지. 무엇인지 적히지 않은 옛 알림과 모르는 종류는 아는 만큼만 말해요. */
export function useSaid(): (one: Notification) => {
  readonly icon: IconName;
  readonly title: string;
  readonly note: string | undefined;
} {
  const t = useTranslations("notifications.said");
  const words = useTranslations("listings.values.Category");
  const roleOf = useTranslations("business.role");
  const inquiry = useInquiryAddress();
  /** 어느 매물인지: 「가상동 603 공장」. */
  const whichOf = ({ address, category = "" }: Detail) =>
    address && [address, wordOf(words, category)].filter(Boolean).join(" ");
  const noteOf = (kind: Kind, detail: Detail, target: string) => {
    const said = `${kind}.${caseOf(kind, detail)}`;
    const values = {
      reason: reasonOf(detail),
      until: detail.until ? formatDay(detail.until) : "",
      told: detail.told ?? "",
      count: detail.count ?? 0,
      role: wordOf(roleOf, `${target}.${detail.role}`) ?? "",
    };
    const note = wordOf(t, said, values) ?? t(`${kind}.plain`, values);
    // 문의를 받지 않을 때 문의하라고 하면 갈 곳이 없어요.
    const object = kind === "listing_taken_down" && inquiry && t(`${kind}.object`);
    return [whichOf(detail), [note, object].filter(Boolean).join(" ")].filter(Boolean).join(" · ");
  };
  return ({ kind, detail, target_kind }) =>
    kind in ICONS
      ? {
          icon: ICONS[kind],
          title: t(`${kind}.title`),
          note: noteOf(kind, detail ?? {}, target_kind),
        }
      : { icon: "bell", title: t("unknown"), note: undefined };
}

/** 누르면 갈 곳. 모두가 보는 매물만 손님의 화면으로, 나머지는 고칠 수 있는 자리로 가요. */
export function placeOf({ kind, detail, target_kind, target_id }: Notification): string | null {
  if (kind === "membership_changed") return ROUTES.me.business;
  switch (target_kind) {
    case "business_claim":
      return ROUTES.me.business;
    // 이미 소속이 있어서 `business` 로 가면 그 소속만 보여요.
    case "business":
      return kind === "business_number_merged" ? ROUTES.me.anotherBusiness : null;
    // 사무소의 매물 여럿을 한꺼번에 물어요.
    case "brokerage":
      return ROUTES.me.listingsAnswer;
    case "conversation":
      return ROUTES.me.talk(target_id);
    case "deal_request":
      return FOR_THE_BROKERAGE.has(kind) ? null : ROUTES.me.deal(target_id);
    case "deal_lead":
      return ROUTES.me.lead(target_id);
    case "listing":
      return listingPlaceOf(kind, detail, target_id);
    default:
      return null;
  }
}

/** 의뢰를 맡는 중개법인의 구성원에게 온 소식. 그 의뢰는 직원 화면에 있어요. */
const FOR_THE_BROKERAGE: ReadonlySet<Kind> = new Set<Kind>([
  "deal_request_new",
  "deal_answered",
  "deal_seller_withdrew",
  "deal_proposed",
]);

function listingPlaceOf(kind: Kind, detail: Notification["detail"], id: string): string | null {
  switch (kind) {
    case "listing_approved":
      return detail?.visibility === "public" ? ROUTES.listings.detail(id) : ROUTES.me.listing(id);
    case "listing_report_decided":
      return detail?.outcome === "no_problem" || detail?.outcome === "acted"
        ? ROUTES.listings.detail(id)
        : null;
    default:
      return ROUTES.me.listing(id);
  }
}
