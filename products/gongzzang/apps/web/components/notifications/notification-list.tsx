"use client";

/**
 * SP6-v: 알림 목록 client component.
 *
 * 최근 365일 알림 fetch + read state 별 표시. mark-all-read 버튼 (kind 별).
 * 단순 list — virtualization 은 FU (수십 건 수준 가정).
 */

import { Button, QueryState } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { toast } from "sonner";

import { NotificationCard } from "@/components/notifications/notification-card";
import { notificationsRead } from "@/lib/data/notifications";
import {
  fetchNotifications,
  markAllNotificationsRead,
  type Notification,
  type NotificationKind,
} from "@/lib/notifications/api";

export function NotificationList(): React.ReactElement {
  const qc = useQueryClient();
  const t = useTranslations("notifications.list");
  const tKind = useTranslations("notifications.list.kind");

  const labelForKind = (kind: NotificationKind | string): string => {
    switch (kind) {
      case "listing_approved":
      case "listing_rejected":
      case "listing_report_decided":
      case "listing_taken_down":
      case "listing_warned":
      case "posting_restricted":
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
      case "listing_given_back":
      case "deal_seller_withdrew":
      case "deal_lead_new":
      case "deal_proposed":
      case "deal_proposal_sent":
      case "listing_asked":
      case "listing_lapsed":
      case "listing_removed":
      case "listing_restored":
      case "posting_restriction_lifted":
      case "deal_still_looking":
      case "conversation_message":
        return tKind(kind);
      default:
        return tKind("other");
    }
  };

  const notifications = useQuery({
    queryKey: ["notifications", "list"],
    queryFn: () => fetchNotifications({ limit: 100 }),
  });

  const markAll = useMutation({
    mutationFn: (kind: NotificationKind) => markAllNotificationsRead(kind),
    onSuccess(count, kind) {
      toast.success(t("markReadSuccess", { count, label: labelForKind(kind) }));
      void qc.invalidateQueries({ queryKey: ["notifications"] });
      // 옆 메뉴의 숫자.
      void notificationsRead(qc);
    },
    onError() {
      toast.error(t("markReadError"));
    },
  });

  return (
    <QueryState read={notifications} failed={t("loadError")} empty={t("empty")}>
      {(all) => (
        <div className="space-y-6">
          {Object.entries(groupByKind(all)).map(([kind, items]) => (
            <section key={kind} aria-labelledby={`heading-${kind}`} className="space-y-3">
              <header className="flex items-center justify-between">
                <h2 id={`heading-${kind}`} className="text-sm font-medium text-ink">
                  {t("groupHeader", {
                    label: labelForKind(kind as NotificationKind),
                    count: items.length,
                  })}
                </h2>
                {items.some((n) => n.read_at == null) && (
                  <Button
                    type="button"
                    variant="ghost"
                    onClick={() => markAll.mutate(kind as NotificationKind)}
                    disabled={markAll.isPending}
                  >
                    {t("markAll")}
                  </Button>
                )}
              </header>
              <div className="space-y-2">
                {items.map((n) => (
                  <NotificationCard key={n.id} notification={n} />
                ))}
              </div>
            </section>
          ))}
        </div>
      )}
    </QueryState>
  );
}

function groupByKind(notifications: Notification[]): Record<string, Notification[]> {
  const groups: Record<string, Notification[]> = {};
  for (const n of notifications) {
    const bucket = groups[n.kind] ?? [];
    bucket.push(n);
    groups[n.kind] = bucket;
  }
  return groups;
}
