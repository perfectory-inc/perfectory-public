/** @jsxImportSource @perfectory/ui */
"use client";

import { IconButton, List, ListRow, Panel, PanelSection, Stack, useNarrow } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { organizationName } from "@/lib/data/business";
import { dealNoticeQuery } from "@/lib/data/deals";
import { unreadOptions } from "@/lib/data/notifications";
import meWords from "@/lib/i18n/messages/me.ko.json";
import sellHomeWords from "@/lib/i18n/messages/sell-home.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { Way } from "../deals/how";
import { Points } from "../deals/terms";
import { MapBoard } from "../frame/map-board";
import { useBusiness, useOffice } from "../me/use-business";
import { Named } from "./named";

const useTranslations = translationsFrom(meWords, sellHomeWords);

/** 휴대폰의 「팔기」: 옆 메뉴의 팔기 묶음이 한 화면이에요. */
export function SellHome(): React.ReactElement {
  const t = useTranslations("sell.home");
  const me = useTranslations("me");
  const router = useRouter();
  const go = (to: string) => () => router.push(to as Route);
  const narrow = useNarrow();
  const office = useOffice();
  const business = useBusiness();
  const [mine] = business.memberships;
  // 아직 모르는데 인증하지 않은 사람에게 하는 말을 하지 않아요.
  const known = !business.loading && !business.failed;
  const { deal_leads: leads = 0 } = useQuery(unreadOptions()).data ?? {};
  return (
    <MapBoard>
      <Slot>
        <Panel
          title={t("title")}
          {...(narrow
            ? {
                actions: (
                  <IconButton
                    icon="bell"
                    label={me("notifications")}
                    onPress={go(ROUTES.me.notifications)}
                  />
                ),
              }
            : { onClose: go(ROUTES.listings.index) })}
        >
          <PanelSection look="question" title={t("ask")}>
            <Stack gap="8">
              <Way
                icon="sell"
                title={t("direct")}
                what={t("directWhat")}
                {...(!office && { fee: t("directFee") })}
                onPress={go(ROUTES.listings.new)}
              />
              {office ? (
                <Way
                  icon="search"
                  title={t("leads")}
                  what={t("leadsWhat")}
                  {...(leads > 0 && { fee: t("leadsNew", { count: leads }) })}
                  onPress={go(ROUTES.me.leads)}
                />
              ) : (
                <ToAgent />
              )}
            </Stack>
            <List>
              <ListRow icon="list" title={t("mine")} href={ROUTES.me.listings} />
              <ListRow
                icon="document"
                title={t("business")}
                {...(known && {
                  note: mine
                    ? t("verified", { name: organizationName(mine.organization) })
                    : t("businessWhat"),
                })}
                href={ROUTES.me.business}
              />
            </List>
            <Ready />
          </PanelSection>
        </Panel>
      </Slot>
    </MapBoard>
  );
}

/** 「중개 맡기기」로 가는 길. 요율은 누르기 전에 보이고, 의뢰를 받지 않으면 길도 없어요. */
export function ToAgent(): React.ReactElement | null {
  const t = useTranslations("sell.home");
  const router = useRouter();
  const notice = useQuery(dealNoticeQuery()).data;
  if (!notice) return null;
  return (
    <Way
      icon="person"
      title={t("agent")}
      what={t("agentWhat")}
      fee={t("agentFee", { fee: notice.fee_percent })}
      onPress={() => router.push(ROUTES.me.agent as Route)}
    />
  );
}

/** 올릴 때 있으면 좋은 것. */
export function Ready(): React.ReactElement {
  const t = useTranslations("sell.home.ready");
  return (
    <Named name={t("title")}>
      <Points
        items={[
          { icon: "locate", title: t("address") },
          { icon: "camera", title: t("photo") },
          { icon: "document", title: t("papers"), note: t("papersWhat") },
        ]}
      />
    </Named>
  );
}
