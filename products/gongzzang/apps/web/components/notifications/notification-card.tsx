"use client";

/**
 * SP6-v: 알림 단건 카드.
 *
 * 글은 무엇이 정해졌는지(`payload.detail`, 회원 계약 Notification.detail)에서 나와요. 그 칸이 없던 때의 알림과
 * 모르는 값은 짧은 글(`plain`)로 보여요. 공개된 매물만 상세로 가고, 나머지는 소유자의 고치는 화면으로 가요.
 */

import { Card, CardContent } from "@gongzzang/ui";
import {
  Ban,
  Building2,
  EyeOff,
  Flag,
  ListChecks,
  type LucideIcon,
  MessageCircle,
  TriangleAlert,
  XCircle,
} from "lucide-react";
import type { Route } from "next";
import Link from "next/link";
import { useTranslations } from "next-intl";

import { REPORT_REASONS } from "@/lib/listings/report";
import {
  type Notification,
  type NotificationDetail,
  NotificationDetailSchema,
} from "@/lib/notifications/api";
import { ROUTES } from "@/lib/routes";

interface NotificationCardProps {
  notification: Notification;
}

export function NotificationCard({ notification }: NotificationCardProps): React.ReactElement {
  const t = useTranslations("notifications");
  const tVisibility = useTranslations("listings.values.Visibility");
  const detail = NotificationDetailSchema.parse(notification.payload.detail);
  const { words, Icon } = CARDS[notification.kind] ?? { words: null, Icon: ListChecks };
  const title = t(words ? `${words}.title` : "default");
  const description = describeDecision(notification.kind, detail, t, tVisibility);
  const href = linkOf(notification, detail);
  const isRead = notification.read_at != null;

  const inner = (
    <Card surface={isRead ? "default" : "cream-card"} className="transition-shadow">
      <CardContent className="flex gap-3 py-4">
        <Icon className="h-5 w-5 shrink-0 text-primary" aria-hidden="true" />
        <div className="flex-1">
          <p className={isRead ? "text-sm text-muted" : "font-medium text-sm"}>{title}</p>
          {description && <p className="mt-1 text-xs text-muted">{description}</p>}
          <p className="mt-2 text-xs text-muted">
            {new Date(notification.created_at).toLocaleString("ko-KR")}
          </p>
        </div>
      </CardContent>
    </Card>
  );

  return href ? (
    <Link href={href as Route} className="block">
      {inner}
    </Link>
  ) : (
    inner
  );
}

type TFn = (key: string, values?: Record<string, string | number>) => string;

const UNTIL_DAY = new Intl.DateTimeFormat("ko-KR", {
  timeZone: "Asia/Seoul",
  year: "numeric",
  month: "long",
  day: "numeric",
});

const CARDS: Record<string, { words: string; Icon: LucideIcon }> = {
  listing_approved: { words: "approved", Icon: ListChecks },
  listing_rejected: { words: "rejected", Icon: XCircle },
  // A report's decision: the reporter hears it, the owner hears what it did; neither hears who.
  listing_report_decided: { words: "reportDecided", Icon: Flag },
  listing_taken_down: { words: "takenDown", Icon: EyeOff },
  listing_warned: { words: "warned", Icon: TriangleAlert },
  posting_restricted: { words: "restricted", Icon: Ban },
  business_taken_over: { words: "businessTakenOver", Icon: Building2 },
  business_number_merged: { words: "businessNumberMerged", Icon: Building2 },
  business_claim_approved: { words: "businessClaimApproved", Icon: Building2 },
  business_claim_refused: { words: "businessClaimRefused", Icon: XCircle },
  // A request for help buying: its member hears it was taken and a listing sent, the brokerage the rest.
  deal_request_received: { words: "dealRequestReceived", Icon: ListChecks },
  deal_request_new: { words: "dealRequestNew", Icon: ListChecks },
  deal_listing_sent: { words: "dealListingSent", Icon: Building2 },
  deal_answered: { words: "dealAnswered", Icon: ListChecks },
  deal_must_agree_again: { words: "dealMustAgreeAgain", Icon: TriangleAlert },
  deal_seller_refused: { words: "dealSellerRefused", Icon: Ban },
  // An owner's listing sold by the brokerage: its owner hears it is there and back, the brokerage that they want out.
  listing_entrusted: { words: "listingEntrusted", Icon: Building2 },
  listing_given_back: { words: "listingGivenBack", Icon: Building2 },
  deal_seller_withdrew: { words: "dealSellerWithdrew", Icon: TriangleAlert },
  // A buyer's request told to local offices, without who asks: the offices hear it, the brokerage what they propose.
  deal_lead_new: { words: "dealLeadNew", Icon: Building2 },
  deal_proposed: { words: "dealProposed", Icon: ListChecks },
  deal_proposal_sent: { words: "dealProposalSent", Icon: ListChecks },
  // Whether a listing is offered still: its owner hears it of each, an office of all of a day at once.
  listing_asked: { words: "listingAsked", Icon: ListChecks },
  listing_lapsed: { words: "listingLapsed", Icon: EyeOff },
  // Staff took a listing down of themselves, or took back that they did, or that its lister may not list.
  listing_removed: { words: "listingRemoved", Icon: EyeOff },
  listing_restored: { words: "listingRestored", Icon: ListChecks },
  posting_restriction_lifted: { words: "restrictionLifted", Icon: ListChecks },
  deal_still_looking: { words: "dealStillLooking", Icon: ListChecks },
  conversation_message: { words: "conversationMessage", Icon: MessageCircle },
};

function describeDecision(
  kind: string,
  detail: NotificationDetail,
  t: TFn,
  tVisibility: TFn,
): string | undefined {
  const reason = REPORT_REASONS.find(({ code }) => code === detail.reason);
  switch (kind) {
    case "listing_approved":
      return detail.visibility
        ? t("approved.description", { visibility: tVisibility(detail.visibility) })
        : t("approved.plain");
    case "listing_removed":
      return detail.told
        ? t("listingRemoved.told", { told: detail.told })
        : t("listingRemoved.plain");
    case "listing_restored":
      if (detail.in_review) return t("listingRestored.inReview");
      return t(detail.still_shown === false ? "listingRestored.waits" : "listingRestored.plain");
    case "listing_rejected":
      return t(detail.still_shown ? "rejected.stillShown" : "rejected.description");
    case "listing_given_back":
      if (detail.in_review) return t("listingGivenBack.inReview");
      return t(detail.still_shown === false ? "listingGivenBack.closed" : "listingGivenBack.plain");
    case "listing_asked":
    case "listing_lapsed": {
      const { words } = CARDS[kind] as { words: string };
      return detail.count ? t(`${words}.many`, { count: detail.count }) : t(`${words}.plain`);
    }
    case "listing_report_decided":
      return t(detail.outcome ? `reportDecided.outcome.${detail.outcome}` : "reportDecided.plain");
    case "listing_taken_down":
      return reason ? t("takenDown.description", { reason: reason.label }) : t("takenDown.plain");
    case "listing_warned":
      return t(reason ? `warned.reason.${reason.code}` : "warned.plain");
    case "posting_restricted":
      return detail.until
        ? t("restricted.description", { until: UNTIL_DAY.format(new Date(detail.until)) })
        : t("restricted.plain");
    case "business_taken_over":
    case "business_number_merged":
    case "business_claim_approved":
    case "business_claim_refused":
    case "deal_request_received":
    case "deal_request_new":
    case "deal_listing_sent":
    case "deal_answered":
    case "deal_must_agree_again":
    case "deal_seller_refused":
    case "listing_entrusted":
    case "deal_seller_withdrew":
    case "deal_lead_new":
    case "deal_proposed":
    case "deal_proposal_sent":
    case "deal_still_looking":
    case "posting_restriction_lifted":
    case "conversation_message":
      return t(`${CARDS[kind]?.words}.${detail.verified_by ?? "plain"}`);
    default:
      return undefined;
  }
}

function linkOf(n: Notification, detail: NotificationDetail): string | undefined {
  if (
    n.kind === "business_number_merged" ||
    n.kind === "business_claim_approved" ||
    n.kind === "business_claim_refused"
  ) {
    return ROUTES.me.business;
  }
  if (n.payload.target_kind === "brokerage") return ROUTES.me.listings;
  const id = n.payload.listing_id;
  if (typeof id !== "string") return undefined;
  switch (n.kind) {
    case "listing_approved":
      return detail.visibility === "public" ? ROUTES.listings.detail(id) : ROUTES.listings.edit(id);
    case "listing_rejected":
    case "listing_taken_down":
    case "listing_warned":
    case "listing_entrusted":
    case "listing_given_back":
    case "listing_asked":
    case "listing_lapsed":
    case "listing_removed":
    case "listing_restored":
      return ROUTES.listings.edit(id);
    case "listing_report_decided":
      return detail.outcome === "no_problem" || detail.outcome === "acted"
        ? ROUTES.listings.detail(id)
        : undefined;
    default:
      return undefined;
  }
}
