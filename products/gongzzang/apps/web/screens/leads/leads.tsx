/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealLead, Organization } from "@perfectory/platform/member";
import { myMembershipsOptions } from "@perfectory/platform/member/query";
import {
  Badge,
  Button,
  List,
  ListRow,
  Panel,
  type PanelCard,
  PanelSection,
  Result,
  Stack,
  Text,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import { useParams, useRouter, useSelectedLayoutSegments } from "next/navigation";
import type { ReactNode } from "react";
import { activityAreasQuery, useLeads } from "@/lib/data/leads";
import dealsWords from "@/lib/i18n/messages/deals.ko.json";
import leadsWords from "@/lib/i18n/messages/leads.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { Split } from "@/parts/card";
import { useSaidConditions } from "../deals/said";
import { MapBoard } from "../frame/map-board";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { useOffice } from "../me/use-business";
import { useSellOut } from "../me/way-out";
import { pagedCards } from "../talks/contact";
import { useAreaLabels, useCame } from "./labels";

const useTranslations = translationsFrom(dealsWords, leadsWords);

/** `/me/leads`: 사무소가 받은 매수 의뢰의 목록과, 그 옆에 열리는 하나나 활동지역. */
export function Leads({ children }: { readonly children: ReactNode }): React.ReactElement {
  const { id } = useParams<{ id?: string }>();
  const [at] = useSelectedLayoutSegments();
  const read = useQuery(myMembershipsOptions());
  const office = useOffice();
  const second = at !== undefined && office !== undefined;
  return (
    <MapBoard>
      <Slot covered={second}>
        {office ? (
          <ListPanel office={office} on={at === "areas" ? "areas" : id} />
        ) : (
          <NotOffice read={read} />
        )}
      </Slot>
      {second && <Slot second>{children}</Slot>}
    </MapBoard>
  );
}

function NotOffice({ read }: { readonly read: Parameters<typeof waitOn>[0] }) {
  const t = useTranslations("leads");
  const router = useRouter();
  const way = useSellOut();
  if (read.isPending || read.isError) {
    return <WaitingPanel title={t("title")} way={way} read={waitOn(read)} />;
  }
  return (
    <Panel title={t("title")} {...way}>
      <PanelSection>
        <Result
          title={t("notOffice")}
          description={t("notOfficeWhat")}
          action={
            <Button onPress={() => router.push(ROUTES.me.business as Route)}>{t("verify")}</Button>
          }
        />
      </PanelSection>
    </Panel>
  );
}

function ListPanel({
  office: { organization_id },
  on,
}: {
  readonly office: Organization;
  readonly on: string | undefined;
}) {
  const t = useTranslations("leads");
  const router = useRouter();
  const way = useSellOut();
  const read = useLeads(organization_id);
  const leads = read.data?.pages.flatMap(({ items }) => items) ?? [];
  const cardOf = useLeadCard(leads, on);
  const toAreas = () => router.push(ROUTES.me.leadAreas as Route);
  const none = (
    <Result
      title={t("none")}
      description={t("noneWhat")}
      action={
        <Button variant="weak" onPress={toAreas}>
          {t("widen")}
        </Button>
      }
    />
  );
  const count = leads.filter(({ ended }) => !ended).length;
  return (
    <Panel
      title={t("title")}
      {...way}
      cards={{
        title: read.data && !read.hasNextPage ? t("count", { count }) : t("some"),
        loading: read.isPending,
        items: [
          {
            id: "areas",
            children: (
              <AreasRow office={organization_id} current={on === "areas"} onPress={toAreas} />
            ),
          },
          ...pagedCards(read, leads.map(cardOf), none),
        ],
      }}
    />
  );
}

/** 이름에 적는 지역의 수. */
const NAMED = 3;

function AreasRow({
  office,
  current,
  onPress,
}: {
  readonly office: string;
  readonly current: boolean;
  readonly onPress: () => void;
}) {
  const t = useTranslations("leads");
  const areas = useQuery(activityAreasQuery(office)).data?.areas ?? [];
  const labels = useAreaLabels(areas)(areas).map(({ label }) => label);
  const named = labels.slice(0, NAMED).join(", ");
  return (
    <List>
      <ListRow
        icon="locate"
        name={t("areas")}
        title={
          labels.length > NAMED ? t("areasMore", { named, count: labels.length - NAMED }) : named
        }
        current={current}
        onPress={onPress}
      />
    </List>
  );
}

/** 의뢰 하나: 제안했는지 → 어디의 무엇 → 값과 면적 → 쓸 일과 온 날. */
function useLeadCard(
  leads: readonly DealLead[],
  on: string | undefined,
): (lead: DealLead) => PanelCard {
  const t = useTranslations("leads");
  const purpose = useTranslations("deals.purpose");
  const sizes = useTranslations("deals.help.what");
  const router = useRouter();
  const came = useCame();
  const { name, said } = useSaidConditions(
    leads.flatMap(({ conditions }) => conditions.regions ?? []),
  );
  return (lead) => {
    const { lead_id: id, conditions, ended, proposals, told_at } = lead;
    const { price, land, building } = said(conditions);
    const what = name(conditions);
    const state = ended
      ? t("ended")
      : proposals.length > 0
        ? t("proposed", { count: proposals.length })
        : t("notYet");
    return {
      id,
      label: [what, price, state].filter(Boolean).join(", "),
      current: id === on,
      onPress: () => router.push(ROUTES.me.lead(id) as Route),
      children: (
        <Stack row gap="12" align="start">
          <Stack gap="4" grow>
            <Text typography="caption" color={ended ? "tertiary" : "brand"} strong>
              {state}
            </Text>
            <Text typography="body" strong>
              {what}
            </Text>
            <Text typography="body-small" color="secondary">
              <Split
                items={[
                  price,
                  land && sizes("land", { range: land }),
                  building && sizes("building", { range: building }),
                ]}
              />
            </Text>
            <Text typography="caption" color="tertiary">
              <Split items={[purpose(lead.purpose), came(told_at)]} />
            </Text>
          </Stack>
          {lead.new && <Badge color="blue">{t("fresh")}</Badge>}
        </Stack>
      ),
    };
  };
}
