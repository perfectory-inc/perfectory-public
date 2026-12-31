/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPrice } from "@perfectory/korean";
import type { DealLead, LeadProposal, Membership } from "@perfectory/platform/member";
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
import { useWhole } from "@perfectory/ui/read";
import type { Route } from "next";
import dynamic from "next/dynamic";
import { useRouter, useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { leadsQuery, useSeeLead } from "@/lib/data/leads";
import { ROUTES } from "@/lib/routes";
import { useSaidConditions } from "../deals/said";
import { Points, useFirmName } from "../deals/terms";
import { ReadPanel } from "../frame/read-panel";
import { useOffice } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { useShortName } from "../talks/who";
import { useCame } from "./labels";

const Propose = dynamic(() => import("./propose").then((loaded) => loaded.Propose), {
  loading: () => null,
});

/** `/me/leads/<번호>`: 찾는 분의 조건 하나와 우리가 제안한 매물. `?propose` 는 제안하기. */
export function Lead({ id }: { readonly id: string }): React.ReactElement {
  const title = useTranslations("leads.lead")("title");
  const way = useWayOut(undefined, ROUTES.me.leads);
  return (
    <ReadPanel title={title} way={way} read={useOffice()}>
      {(office) => <Found id={id} office={office} title={title} way={way} />}
    </ReadPanel>
  );
}

function Found({
  id,
  office,
  title,
  way,
}: {
  readonly id: string;
  readonly office: Membership;
  readonly title: string;
  readonly way: ReturnType<typeof useWayOut>;
}) {
  const t = useTranslations("leads.lead");
  const proposing = useSearchParams().has("propose");
  const { organization_id } = office.organization;
  const isIt = ({ lead_id }: DealLead) => lead_id === id;
  // 알림에서 온 오래된 의뢰는 뒤의 쪽에 있어요.
  const read = useWhole(leadsQuery(organization_id), (pages) =>
    pages.some(({ items }) => items.some(isIt)),
  ).map((pages) => pages.flatMap(({ items }) => items).find(isIt));
  return (
    <ReadPanel title={title} way={way} read={read} none={{ title: t("gone"), what: t("goneWhat") }}>
      {(lead) =>
        proposing && !lead.ended ? (
          <Propose key={id} lead={lead} office={organization_id} />
        ) : (
          <One key={id} lead={lead} office={office} />
        )
      }
    </ReadPanel>
  );
}

function One({
  lead,
  office: { organization, can },
}: {
  readonly lead: DealLead;
  readonly office: Membership;
}) {
  const t = useTranslations("leads.lead");
  const came = useCame()(lead.told_at);
  const deals = useTranslations("deals");
  const router = useRouter();
  const way = useWayOut(undefined, ROUTES.me.leads);
  // 제안은 대표와 소속공인중개사가 해요.
  const acts = can.includes("offer");
  const firm = useFirmName();
  const { conditions, ended, proposals, purpose, lead_id } = lead;
  const { rows, name } = useSaidConditions(conditions.regions ?? []);
  useSeeLead(organization.organization_id, lead);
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
