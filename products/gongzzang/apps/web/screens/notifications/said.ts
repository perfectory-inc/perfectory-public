"use client";

import type { Notification } from "@perfectory/platform/member";
import type { IconName } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { formatDay } from "@/lib/data/business";
import { REPORT_REASONS } from "@/lib/listings/report";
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
  business_claim_approved: "factory",
  business_claim_refused: "warning",
  deal_request_received: "search",
  deal_request_new: "search",
  deal_listing_sent: "person",
  deal_answered: "person",
  deal_must_agree_again: "warning",
  deal_seller_refused: "person",
  conversation_message: "chat",
};

const reasonOf = ({ reason }: Detail) => REPORT_REASONS.find(({ code }) => code === reason);

/** 같은 종류 안에서 무엇이 정해졌는지: `notifications.said.<종류>` 아래의 어느 글. */
function caseOf(kind: Kind, detail: Detail): string {
  switch (kind) {
    case "listing_approved":
      return detail.visibility ?? "plain";
    case "listing_rejected":
      return detail.still_shown ? "stillShown" : "plain";
    case "listing_report_decided":
      return detail.outcome ?? "plain";
    case "listing_taken_down":
      return reasonOf(detail) ? "why" : "plain";
    case "listing_warned":
      return reasonOf(detail)?.code ?? "plain";
    case "posting_restricted":
      return detail.until ? "until" : "plain";
    default:
      return detail.verified_by ?? "plain";
  }
}

/** 알림 하나의 그림, 제목, 무엇이 정해졌는지. 무엇인지 적히지 않은 옛 알림과 모르는 종류는 아는 만큼만 말해요. */
export function useSaid(): (one: Notification) => {
  readonly icon: IconName;
  readonly title: string;
  readonly note: string | undefined;
} {
  const t = useTranslations("notifications.said");
  const words = useTranslations("listings.values.Category");
  /** 어느 매물인지: 「가상동 603 공장」. */
  const whichOf = ({ address, category = "" }: Detail) =>
    address && [address, words.has(category) && words(category)].filter(Boolean).join(" ");
  const noteOf = (kind: Kind, detail: Detail) => {
    const said = `${kind}.${caseOf(kind, detail)}`;
    const note = t(t.has(said) ? said : `${kind}.plain`, {
      reason: reasonOf(detail)?.label ?? "",
      until: detail.until ? formatDay(detail.until) : "",
    });
    return [whichOf(detail), note].filter(Boolean).join(" · ");
  };
  return ({ kind, detail }) =>
    kind in ICONS
      ? { icon: ICONS[kind], title: t(`${kind}.title`), note: noteOf(kind, detail ?? {}) }
      : { icon: "bell", title: t("unknown"), note: undefined };
}

/** 누르면 갈 곳. 모두가 보는 매물만 손님의 화면으로, 나머지는 고칠 수 있는 자리로 가요. */
export function placeOf({ kind, detail, target_kind, target_id }: Notification): string | null {
  if (kind === "business_claim_approved" || kind === "business_claim_refused") {
    return ROUTES.me.business;
  }
  if (target_kind !== "listing") return null;
  switch (kind) {
    case "listing_approved":
      return detail?.visibility === "public"
        ? ROUTES.listings.detail(target_id)
        : ROUTES.me.listing(target_id);
    case "listing_rejected":
    case "listing_taken_down":
    case "listing_warned":
      return ROUTES.me.listing(target_id);
    case "listing_report_decided":
      return detail?.outcome === "no_problem" || detail?.outcome === "acted"
        ? ROUTES.listings.detail(target_id)
        : null;
    default:
      return null;
  }
}
