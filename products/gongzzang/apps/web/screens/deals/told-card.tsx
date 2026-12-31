/** @jsxImportSource @perfectory/ui */
"use client";

import { Icon, type PanelCard, Stack, Text } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import dealsWords from "@/lib/i18n/messages/deals.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { useTold } from "@/stores/told";

const useTranslations = translationsFrom(dealsWords);

/** 방금 맡긴 찾기 의뢰: 지도의 목록 맨 위에 한 장. */
export function useToldCard(): readonly PanelCard[] {
  const t = useTranslations("deals.help.told");
  const router = useRouter();
  const deal = useTold((state) => state.deal);
  if (!deal) return [];
  return [
    {
      id: "told",
      label: `${t("title")}, ${t("see")}`,
      onPress: () => router.push(ROUTES.me.deal(deal) as Route),
      children: (
        <Stack row gap="12" align="center">
          <Icon name="check" />
          <Stack gap="4" grow>
            <Text typography="body-small" strong>
              {t("title")}
            </Text>
            <Text typography="caption" color="brand" strong>
              {t("see")}
            </Text>
          </Stack>
          <Icon name="right" size={16} />
        </Stack>
      ),
    },
  ];
}
