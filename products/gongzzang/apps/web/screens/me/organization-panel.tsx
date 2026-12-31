/** @jsxImportSource @perfectory/ui */
"use client";

import type { Membership } from "@perfectory/platform/member";
import {
  changeBrokerageContactMutation,
  endMembershipMutation,
  myBrokerageContactOptions,
  myBrokerageContactQueryKey,
  organizationMembersOptions,
} from "@perfectory/platform/member/query";
import {
  Button,
  InfoList,
  List,
  ListRow,
  Panel,
  PanelSection,
  Result,
  Skeleton,
  Stack,
  Switch,
  Text,
  toast,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useState } from "react";
import {
  businessChanged,
  formatBusinessNo,
  formatDay,
  organizationName,
} from "@/lib/data/business";
import { TALKS_KEY } from "@/lib/data/talks";
import businessPeopleWords from "@/lib/i18n/messages/business-people.ko.json";
import businessRoleWords from "@/lib/i18n/messages/business-role.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { useRefusal } from "@/lib/members/use-refusal";
import { ROUTES } from "@/lib/routes";
import { useAlias } from "./use-alias";
import { useBusiness } from "./use-business";
import { WaitingPanel } from "./waiting-panel";
import { useWayOut } from "./way-out";

const useTranslations = translationsFrom(businessPeopleWords, businessRoleWords);

/** 내 소속 하나(`/me/business/<번호>`). */
export function OrganizationPanel({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("business.organization");
  const business = useBusiness();
  const mine = business.memberships.find(({ organization }) => organization.organization_id === id);
  return mine ? <One mine={mine} /> : <WaitingPanel title={t("title")} read={business} />;
}

function Workplaces({
  of,
}: {
  readonly of: Membership["organization"]["workplaces"];
}): React.ReactElement | null {
  const t = useTranslations("business.organization");
  // The one it has is a row of the record above.
  if (of.length < 2) return null;
  return (
    <PanelSection title={t("workplaces")}>
      <List>
        {of.map((one) => (
          <ListRow
            key={one.registration_number}
            title={formatBusinessNo(one.registration_number)}
            note={[
              one.trade_name,
              t(one.standing === "merged" ? "merged" : `standing.${one.standing}`),
            ]
              .filter(Boolean)
              .join(" · ")}
          />
        ))}
      </List>
    </PanelSection>
  );
}

function One({ mine }: { readonly mine: Membership }): React.ReactElement {
  const t = useTranslations("business.organization");
  const roleOf = useTranslations("business.role");
  const router = useRouter();
  const queryClient = useQueryClient();
  const refusal = useRefusal();
  const wayOut = useWayOut();
  const [asking, setAsking] = useState(false);
  const { organization, role, joined_at, member_id } = mine;
  const { kind, organization_id, registration_number, standing, workplaces } = organization;
  const name = organizationName(organization);
  const only = workplaces.length === 1 ? workplaces[0] : undefined;
  const open = standing === "open";
  const alias = useAlias("business", organization_id === useNamed());
  const leaving = useMutation({
    ...endMembershipMutation(),
    onSuccess: async () => {
      toast(t("left", { name }));
      router.push(ROUTES.me.index as Route);
      await businessChanged(queryClient);
    },
  });
  return (
    <Panel
      title={t("title")}
      {...wayOut}
      footer={
        open && (
          <Button block size="l" onPress={() => router.push(ROUTES.listings.new as Route)}>
            {t("newListing")}
          </Button>
        )
      }
      ask={
        alias.ask ??
        (asking
          ? {
              title: t("leave.title", { name }),
              description: t(`leave.${kind}`),
              onClose: () => setAsking(false),
              children: (
                <Stack gap="8">
                  {leaving.isError && (
                    <Text as="p" typography="body-small" color="danger" role="alert">
                      {refusal(leaving.error, t("leave.failed"))}
                    </Text>
                  )}
                  <Button
                    block
                    size="l"
                    color="danger"
                    loading={leaving.isPending || leaving.isSuccess}
                    onPress={() => leaving.mutate({ path: { organization_id, member_id } })}
                  >
                    {t("leave.confirm")}
                  </Button>
                  <Button
                    block
                    size="l"
                    color="neutral"
                    variant="weak"
                    onPress={() => setAsking(false)}
                  >
                    {t("leave.stay")}
                  </Button>
                </Stack>
              ),
            }
          : undefined)
      }
    >
      <PanelSection
        look="question"
        title={open ? t("open.title", { name }) : t(`${standing}.title`)}
        description={t(`${standing}.what`)}
        asset={open ? { icon: "check" } : { icon: "warning", color: "red" }}
      >
        <InfoList
          rows={[
            !open && [t("name"), name],
            [t("role"), wordOf(roleOf, `${kind}.${role}`)],
            [t(role === "representative" ? "verifiedOn" : "joinedOn"), formatDay(joined_at)],
            registration_number !== null && [t("number.brokerage"), registration_number],
            only !== undefined && [
              t("number.business"),
              formatBusinessNo(only.registration_number),
            ],
            [t(`record.${kind}`), t(`standing.${standing}`)],
          ]}
        />
      </PanelSection>
      <Workplaces of={workplaces} />
      {kind === "brokerage" && role === "representative" && <People id={organization_id} />}
      {kind === "business" && open && <Brokerage />}
      <PanelSection>
        <List>
          {alias.row}
          {kind === "business" && (
            <ListRow icon="plus" title={t("another")} href={ROUTES.me.anotherBusiness} />
          )}
          <ListRow danger icon="close" title={t(`out.${kind}`)} onPress={() => setAsking(true)} />
        </List>
      </PanelSection>
    </Panel>
  );
}

/** 대화에서 그 별명으로 보이는 사업자: 영업 중인 곳이 여럿이면 가장 먼저 들어간 곳이에요. */
const useNamed = (): string | undefined =>
  useBusiness()
    .memberships.filter(
      ({ organization }) => organization.kind === "business" && organization.standing === "open",
    )
    .toSorted((a, b) => a.joined_at.localeCompare(b.joined_at))[0]?.organization.organization_id;

/** 그만 받기로 한 중개법인의 연락을 다시 받아요. 받고 있으면 할 말이 없어요. */
function Brokerage(): React.ReactElement | null {
  const t = useTranslations("business.brokerage");
  const client = useQueryClient();
  const { data } = useQuery(myBrokerageContactOptions());
  const change = useMutation({
    ...changeBrokerageContactMutation(),
    onSuccess: (now) => {
      client.setQueryData(myBrokerageContactQueryKey(), now);
      // 막혔던 대화도 함께 풀려요.
      for (const queryKey of [TALKS_KEY, ["talk"]]) void client.invalidateQueries({ queryKey });
      toast(t("again"));
    },
    onError: () => toast(t("failed"), { done: false }),
  });
  if (!data?.refused) return null;
  return (
    <PanelSection>
      <Switch
        label={t("label", { firm: data.brokerage ?? t("firm") })}
        help={t("help")}
        on={change.isPending}
        disabled={change.isPending}
        onChange={() => change.mutate({ body: { refused: false } })}
      />
    </PanelSection>
  );
}

/** 함께하는 사람: 대표 말고 이 사무소의 직원들. */
function People({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("business.people");
  const role = useTranslations("business.role.brokerage");
  const router = useRouter();
  const people = useQuery(organizationMembersOptions({ path: { organization_id: id } }));
  const staff = people.data?.filter((person) => person.role !== "representative") ?? [];
  return (
    <PanelSection
      title={staff.length > 0 ? t("count", { count: staff.length }) : t("title")}
      side={
        <Button
          size="s"
          variant="weak"
          onPress={() => router.push(ROUTES.me.organizationInvite(id) as Route)}
        >
          {t("invite")}
        </Button>
      }
    >
      {people.isPending ? (
        <Skeleton size="block" />
      ) : people.isLoadingError ? (
        <Result
          failed
          title={t("loadFailed")}
          action={
            <Button
              size="s"
              color="neutral"
              variant="weak"
              loading={people.isFetching}
              onPress={() => void people.refetch()}
            >
              {t("reload")}
            </Button>
          }
        />
      ) : staff.length > 0 ? (
        <List>
          {staff.map((person) => (
            <ListRow
              key={person.member_id}
              icon="person"
              title={person.name ?? person.contact_hint ?? t("unknown")}
              note={t("since", { role: role(person.role), day: formatDay(person.joined_at) })}
              href={ROUTES.me.organizationPerson(id, person.member_id)}
            />
          ))}
        </List>
      ) : (
        <Text as="p" typography="body-small" color="tertiary">
          {t("alone")}
        </Text>
      )}
    </PanelSection>
  );
}
