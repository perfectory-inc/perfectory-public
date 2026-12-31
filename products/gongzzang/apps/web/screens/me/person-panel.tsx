/** @jsxImportSource @perfectory/ui */
"use client";

import { formatDay } from "@perfectory/korean";
import type { Duty, OrganizationMember } from "@perfectory/platform/member";
import {
  endMembershipMutation,
  organizationMembersOptions,
  setMemberRoleMutation,
} from "@perfectory/platform/member/query";
import {
  Alert,
  Button,
  Form,
  InfoList,
  Panel,
  PanelSection,
  RadioCards,
  Stack,
  Text,
  toast,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { peopleChanged } from "@/lib/data/business";
import { useRefusal } from "@/lib/members/use-refusal";
import { ROUTES } from "@/lib/routes";
import { WaitingPanel } from "./waiting-panel";
import { useWayOut } from "./way-out";

/** 사무소의 한 사람: 직위를 바꾸거나 내보내요. */
export function PersonPanel({
  id,
  member,
}: {
  readonly id: string;
  readonly member: string;
}): React.ReactElement {
  const t = useTranslations("business.person");
  const people = useQuery(organizationMembersOptions({ path: { organization_id: id } }));
  const person = people.data?.find(
    ({ member_id, may_be }) => member_id === member && may_be.length > 0,
  );
  if (person) return <One id={id} person={person} />;
  return (
    <WaitingPanel
      title={t("title")}
      back={ROUTES.me.organization(id)}
      read={{
        loading: people.isPending,
        failed: people.isLoadingError,
        again: () => void people.refetch(),
      }}
    />
  );
}

/** 직위가 할 수 있는 일을 한 문장으로. 매물을 맡는 사람은 적기도 하니 맡는다고만 해요. */
function useDoes() {
  const t = useTranslations("business.person.does");
  return (can: readonly Duty[]): string => {
    const writes = can.includes("take_charge") ? "take_charge" : "write_listings";
    const said = ([writes, "answer", "offer"] as const).filter((duty) => can.includes(duty));
    const does = said
      .map((duty, at) => t(duty, { last: String(at === said.length - 1) }))
      .join(", ");
    return can.includes("answer") ? does : `${does}. ${t("readOnly")}`;
  };
}

function One({
  id,
  person,
}: {
  readonly id: string;
  readonly person: OrganizationMember;
}): React.ReactElement {
  const t = useTranslations("business.person");
  const roleOf = useTranslations("business.role.brokerage");
  const doesOf = useDoes();
  const router = useRouter();
  const back = ROUTES.me.organization(id);
  const wayOut = useWayOut(back);
  const refusal = useRefusal();
  const queryClient = useQueryClient();
  const [role, setRole] = useState(person.role);
  const [asking, setAsking] = useState(false);
  const name = person.name ?? person.contact_hint ?? t("unknown");
  const path = { organization_id: id, member_id: person.member_id };
  const done = async (said: string) => {
    toast(said);
    router.push(back as Route);
    await peopleChanged(queryClient, id);
  };
  const change = useMutation({
    ...setMemberRoleMutation(),
    onSuccess: () => done(t("changed", { name, role: roleOf(role) })),
  });
  const remove = useMutation({
    ...endMembershipMutation(),
    onSuccess: () => done(t("removed", { name })),
  });
  const same = role === person.role;
  const { roster } = person;
  // 대표가 정한 직위는 막지 않아요. 손님에게는 명부의 구분이 보인다는 것만 알려요.
  const differs = role === "broker" && (!roster || roster.role === "assistant");
  return (
    <Form
      onSubmit={() => (same ? router.push(back as Route) : change.mutate({ path, body: { role } }))}
    >
      <Panel
        title={name}
        {...wayOut}
        note={
          change.isError && (
            <Text as="p" typography="body-small" color="danger" role="alert">
              {refusal(change.error, t("changeFailed"))}
            </Text>
          )
        }
        footer={
          <>
            <Button size="l" color="neutral" variant="weak" onPress={() => setAsking(true)}>
              {t("remove")}
            </Button>
            <Button block size="l" type="submit" loading={change.isPending || change.isSuccess}>
              {t(same ? "keep" : "change")}
            </Button>
          </>
        }
        ask={
          asking
            ? {
                title: t("ask.title", { name }),
                description: t("ask.what"),
                onClose: () => setAsking(false),
                children: (
                  <Stack gap="8">
                    {remove.isError && (
                      <Text as="p" typography="body-small" color="danger" role="alert">
                        {refusal(remove.error, t("removeFailed"))}
                      </Text>
                    )}
                    <Button
                      block
                      size="l"
                      color="danger"
                      loading={remove.isPending || remove.isSuccess}
                      onPress={() => remove.mutate({ path })}
                    >
                      {t("remove")}
                    </Button>
                    <Button
                      block
                      size="l"
                      color="neutral"
                      variant="weak"
                      onPress={() => setAsking(false)}
                    >
                      {t("keep")}
                    </Button>
                  </Stack>
                ),
              }
            : undefined
        }
      >
        <PanelSection look="question" title={t("question")} description={t("what")}>
          <RadioCards
            label={t("role")}
            value={role}
            onChange={setRole}
            items={person.may_be.map(({ role: each, can }) => ({
              value: each,
              label: roleOf(each),
              note: doesOf(can),
            }))}
          />
          {differs && (
            <Alert
              color="yellow"
              icon="warning"
              title={
                roster
                  ? t("roster.other", { division: roster.division ?? roleOf("assistant") })
                  : t("roster.none")
              }
            >
              {t("roster.what")}
            </Alert>
          )}
        </PanelSection>
        <PanelSection>
          <InfoList
            rows={[
              person.contact_hint && [t("email"), person.contact_hint],
              [t("joinedOn"), formatDay(person.joined_at)],
            ]}
          />
        </PanelSection>
      </Panel>
    </Form>
  );
}
