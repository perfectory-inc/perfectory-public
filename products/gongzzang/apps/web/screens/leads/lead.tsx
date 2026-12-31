/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPrice } from "@perfectory/korean";
import type { DealLead, LeadProposal } from "@perfectory/platform/member";
import {
  Button,
  InfoList,
  List,
  ListRow,
  type ListRowProps,
  Panel,
  PanelSection,
  Stack,
  Text,
} from "@perfectory/ui";
import type { Route } from "next";
import dynamic from "next/dynamic";
import { useRouter, useSearchParams } from "next/navigation";
import { useEffect } from "react";
import { useLeads, useSeeLead } from "@/lib/data/leads";
import dealsWords from "@/lib/i18n/messages/deals.ko.json";
import leadsWords from "@/lib/i18n/messages/leads.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { listingWords } from "@/lib/listings/words";
import { ROUTES } from "@/lib/routes";
import { useSaidConditions } from "../deals/said";
import { Points, useFirmName } from "../deals/terms";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { useBusiness, useOffice } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { useShortName } from "../talks/who";
import { useCame } from "./labels";

const useTranslations = translationsFrom(dealsWords, leadsWords, listingWords);

const Propose = dynamic(() => import("./propose").then((loaded) => loaded.Propose), {
  loading: () => null,
});

/** 매물을 올리고 제안할 수 있는 사람: 중개보조원은 아니에요. */
export const useActs = (office: string | undefined): boolean =>
  useBusiness().memberships.some(
    ({ organization, role }) => organization.organization_id === office && role !== "assistant",
  );

/** `/me/leads/<번호>`: 찾는 분의 조건 하나와 우리가 제안한 매물. `?propose` 는 제안하기. */
export function Lead({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("leads.lead");
  const way = useWayOut(undefined, ROUTES.me.leads);
  const office = useOffice()?.organization_id;
  const proposing = useSearchParams().has("propose");
  const read = useLeads(office);
  const { hasNextPage, isFetching, isError, fetchNextPage } = read;
  const lead = read.data?.pages.flatMap(({ items }) => items).find(({ lead_id }) => lead_id === id);
  // 알림에서 온 오래된 의뢰는 뒤의 쪽에 있어요.
  const further = !lead && hasNextPage && !isError;
  useEffect(() => {
    if (further && !isFetching) void fetchNextPage();
  }, [further, isFetching, fetchNextPage]);
  if (!lead) {
    return (
      <WaitingPanel
        title={t("title")}
        way={way}
        read={{ ...waitOn(read), loading: read.isPending || further }}
        none={{ title: t("gone"), what: t("goneWhat") }}
      />
    );
  }
  return proposing && !lead.ended ? (
    <Propose key={id} lead={lead} office={office} />
  ) : (
    <One key={id} lead={lead} office={office} />
  );
}

function One({ lead, office }: { readonly lead: DealLead; readonly office: string | undefined }) {
  const t = useTranslations("leads.lead");
  const came = useCame()(lead.told_at);
  const deals = useTranslations("deals");
  const router = useRouter();
  const way = useWayOut(undefined, ROUTES.me.leads);
  const acts = useActs(office);
  const firm = useFirmName();
  const { conditions, ended, proposals, purpose, lead_id } = lead;
  const { rows, name } = useSaidConditions(conditions.regions ?? []);
  useSeeLead(office, lead);
  return (
    <Panel
      title={t("title")}
      {...way}
      note={!ended && !acts && t("assistant")}
      footer={
        !ended &&
        acts && (
          <Button
            block
            size="l"
            onPress={() => router.push(ROUTES.me.leadProposal(lead_id) as Route)}
          >
            {t(proposals.length > 0 ? "more" : "propose")}
          </Button>
        )
      }
    >
      <PanelSection>
        <Stack gap="4">
          <Text typography="caption" color="tertiary">
            {came}
          </Text>
          <Text as="h2" typography="title">
            {name(conditions)}
          </Text>
          {ended && (
            <Text as="p" typography="body-small" color="tertiary">
              {t("endedWhat")}
            </Text>
          )}
        </Stack>
      </PanelSection>
      <PanelSection>
        <InfoList
          look="lines"
          rows={[[deals("row.why"), deals(`purpose.${purpose}`)], ...rows(conditions)]}
        />
      </PanelSection>
      {proposals.length > 0 && (
        <PanelSection title={t("mine", { count: proposals.length })}>
          <List>
            {proposals.map((each) => (
              <Proposed key={each.listing_id} of={each} />
            ))}
          </List>
        </PanelSection>
      )}
      {!ended && (
        <PanelSection title={t("next")}>
          <Points
            items={[
              { icon: "search", title: t("first", { firm }), note: t("firstWhat") },
              { icon: "chat", title: t("then"), note: t("thenWhat") },
            ]}
          />
        </PanelSection>
      )}
    </Panel>
  );
}

const MARKS = { with_agent: "blue", sent: "green", ended: "grey" } as const satisfies Record<
  LeadProposal["state"],
  NonNullable<ListRowProps["mark"]>["color"]
>;

function Proposed({
  of: { listing_id, address, category, price_krw: price, state },
}: {
  readonly of: LeadProposal;
}) {
  const t = useTranslations("leads.lead.state");
  const words = useTranslations("listings.values");
  const router = useRouter();
  const title = useShortName()({ address, category });
  return (
    <ListRow
      icon="factory"
      title={title}
      {...(price !== null && { note: `${words("DealType.sale")} ${formatPrice(price)}` })}
      mark={{ label: t(state), color: MARKS[state] }}
      onPress={() => router.push(ROUTES.me.listing(listing_id) as Route)}
    />
  );
}
