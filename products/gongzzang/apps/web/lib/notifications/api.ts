/**
 * SP6-v: 알림 API client (zod schemas + fetch + mutations).
 *
 * 알림은 플랫폼 회원 서비스에 있고 공짱 API 가 이 모양으로 옮겨 줘요 — payload 에는 종류와 id, 무엇이 정해졌는지
 * (`detail`)만 있어요 (이름·제목 없음).
 */

import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";

export const NOTIFICATION_KINDS = [
  "listing_approved",
  "listing_rejected",
  "listing_report_decided",
  "listing_taken_down",
  "listing_warned",
  "posting_restricted",
  "business_taken_over",
  "business_claim_approved",
  "business_claim_refused",
  "deal_request_received",
  "deal_request_new",
  "deal_listing_sent",
  "deal_answered",
  "deal_must_agree_again",
  "deal_seller_refused",
  "listing_entrusted",
  "listing_given_back",
  "deal_seller_withdrew",
  "deal_lead_new",
  "deal_proposed",
  "deal_proposal_sent",
  "listing_asked",
  "listing_lapsed",
  "deal_still_looking",
  "conversation_message",
  "other",
] as const;

export type NotificationKind = (typeof NOTIFICATION_KINDS)[number];

export const NotificationSchema = z.object({
  id: z.string(),
  kind: z.string(),
  payload: z.record(z.string(), z.unknown()),
  read_at: z.string().nullish(),
  created_at: z.string(),
});

export type Notification = z.infer<typeof NotificationSchema>;

/** What was decided, each kind its own part (the member contract's `Notification.detail`); a value not known is none. */
export const NotificationDetailSchema = z
  .object({
    visibility: z.enum(["private", "verified_business", "public"]).optional().catch(undefined),
    still_shown: z.boolean().optional().catch(undefined),
    in_review: z.boolean().optional().catch(undefined),
    outcome: z
      .enum(["taken_down", "already_down", "no_problem", "acted"])
      .optional()
      .catch(undefined),
    reason: z.string().optional().catch(undefined),
    until: z.string().datetime({ offset: true }).optional().catch(undefined),
    count: z.number().int().positive().optional().catch(undefined),
    verified_by: z.enum(["nts", "staff", "roster"]).optional().catch(undefined),
  })
  .catch({});

export type NotificationDetail = z.infer<typeof NotificationDetailSchema>;

export const ListResponseSchema = z.object({
  notifications: z.array(NotificationSchema),
});

export const UnreadCountResponseSchema = z.object({
  count: z.number().int().nonnegative(),
});

export interface ListNotificationsInput {
  unreadOnly?: boolean;
  limit?: number;
}

export async function fetchNotifications(
  input: ListNotificationsInput = {},
): Promise<Notification[]> {
  const sp = new URLSearchParams();
  if (input.unreadOnly) sp.set("unread_only", "true");
  if (input.limit !== undefined) sp.set("limit", String(input.limit));
  const json = await apiProxyClient.notificationsList.getJson<unknown>({ searchParams: sp });
  return ListResponseSchema.parse(json).notifications;
}

export async function fetchUnreadCount(): Promise<number> {
  const json = await apiProxyClient.notificationsUnreadCount.getJson<unknown>();
  return UnreadCountResponseSchema.parse(json).count;
}

export async function markAllNotificationsRead(kind: NotificationKind): Promise<number> {
  const json = await apiProxyClient.notificationsMarkAllRead.postJson<unknown>({
    searchParams: new URLSearchParams({ kind }),
  });
  return z.object({ marked_count: z.number().int().nonnegative() }).parse(json).marked_count;
}
