/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealRequest } from "@perfectory/platform/member";
import { Badge, type PanelCard, Stack, Text } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import dealsWords from "@/lib/i18n/messages/deals.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { useDay } from "../notifications/when";
import { useDealNames } from "./said";

const useTranslations = translationsFrom(dealsWords);

/** 목록의 의뢰 하나: 어디까지 왔는지 → 이름 → 언제 의뢰했는지. */
export function useDealCard(
  deals: readonly DealRequest[],
  on: string | undefined,
): (deal: DealRequest) => PanelCard {
  const t = useTranslations("deals");
  const router = useRouter();
  const day = useDay();
  const nameOf = useDealNames(deals);
  return (deal) => {
    const { request_id: id, side, status, new_listings: fresh, created_at } = deal;
    const said = t(`status.${side}.${status}.title`);
    const name = nameOf(deal);
    return {
      id,
      label: `${name}, ${said}`,
      current: id === on,
      onPress: () => router.push(ROUTES.me.deal(id) as Route),
      children: (
        <Stack row gap="12" align="start">
          <Stack gap="4" grow>
            <Text typography="caption" color={status === "ended" ? "tertiary" : "brand"} strong>
              {said}
            </Text>
            <Text typography="body" strong>
              {name}
            </Text>
            <Text typography="caption" color="tertiary">
              {t("asked", { what: t(`side.${side}`), day: day(created_at, Date.now()) })}
            </Text>
          </Stack>
          {fresh > 0 && <Badge color="blue">{t("fresh", { count: fresh })}</Badge>}
        </Stack>
      ),
    };
  };
}
