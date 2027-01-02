/** @jsxImportSource @perfectory/ui */
"use client";

import type { Membership } from "@perfectory/platform/member";
import { IconButton, List, ListRow, Panel, PanelSection, Stack, useNarrow } from "@perfectory/ui";
import { useExtra, useRead } from "@perfectory/ui/read";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useAside } from "@/lib/aside";
import { organizationName } from "@/lib/data/business";
import { dealNoticeQuery } from "@/lib/data/deals";
import { unreadOptions } from "@/lib/data/notifications";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { Way } from "../deals/how";
import { Points } from "../deals/terms";
import { MapBoard } from "../frame/map-board";
import { ReadPart } from "../frame/read-panel";
import { useMemberships } from "../me/use-business";
import { Named } from "./named";

/** 휴대폰의 「팔기」: 옆 메뉴의 팔기 묶음이 한 화면이에요. */
export function SellHome(): React.ReactElement {
  const t = useTranslations("sell.home");
  const me = useTranslations("me");
  const router = useRouter();
  const go = (to: string) => () => router.push(to as Route);
  const narrow = useNarrow();
  const read = useMemberships();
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
            <ReadPart read={read}>{(memberships) => <Ways memberships={memberships} />}</ReadPart>
            <Ready />
          </PanelSection>
        </Panel>
      </Slot>
    </MapBoard>
  );
}

/** 파는 길들. 사무소 사람에게는 맡기는 길 대신 받은 의뢰로 가는 길이 있어요. */
function Ways({ memberships }: { readonly memberships: readonly Membership[] }) {
  const t = useTranslations("sell.home");
  const router = useRouter();
  const go = (to: string) => () => router.push(to as Route);
  const [mine] = memberships;
  const office = memberships.some(({ organization }) => organization.kind === "brokerage");
  const leads = useAside(useRead(office ? unreadOptions() : null), "unread")?.deal_leads ?? 0;
  return (
    <>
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
          note={
            mine ? t("verified", { name: organizationName(mine.organization) }) : t("businessWhat")
          }
          href={ROUTES.me.business}
        />
      </List>
    </>
  );
}

/** 「중개 맡기기」로 가는 길. 요율은 누르기 전에 보이고, 의뢰를 받지 않으면 길도 없어요. */
export function ToAgent(): React.ReactElement | null {
  const t = useTranslations("sell.home");
  const router = useRouter();
  const notice = useExtra(useRead(dealNoticeQuery()), t("agent"));
  if (!notice) return null;
  return (
    <Way
      icon="person"
      title={t("agent")}
      what={t("agentWhat")}
      fee={notice.words.sell_fee}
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
