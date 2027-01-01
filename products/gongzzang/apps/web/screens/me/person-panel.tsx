/** @jsxImportSource @perfectory/ui */
"use client";

import { formatDay } from "@perfectory/korean";
import {
  type Duty,
  endMembership,
  type OrganizationMember,
  setMemberRole,
} from "@perfectory/platform/member";
import { organizationMembersOptions } from "@perfectory/platform/member/query";
import {
  Alert,
  Button,
  Form,
  InfoList,
  Panel,
  PanelSection,
  RadioCards,
  Stack,
  toast,
} from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { peopleChanged } from "@/lib/data/business";
import { ROUTES } from "@/lib/routes";
import { useSend } from "@/lib/send";
import { ReadPanel } from "./read-panel";
import { useWayOut } from "./way-out";

/** 사무소의 한 사람: 직위를 바꾸거나 내보내요. */
export function PersonPanel({
  id,
  member,
}: {
  readonly id: string;
  readonly member: string;
}): React.ReactNode {
  const t = useTranslations("business.person");
  const person = useRead(organizationMembersOptions({ path: { organization_id: id } })).map(
    (people) => people.find(({ member_id, may_be }) => member_id === member && may_be.length > 0),
  );
  return (
    <ReadPanel title={t("title")} back={ROUTES.me.organization(id)} read={person}>
      {(one) => <One id={id} person={one} />}
    </ReadPanel>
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
  const change = useSend({
    shows: "after",
    leaves: true,
    tells: "here",
    failed: t("changeFailed"),
    send: () => setMemberRole({ path, body: { role } }),
    done: () => done(t("changed", { name, role: roleOf(role) })),
  });
  const remove = useSend({
    shows: "after",
    leaves: true,
    tells: "here",
    failed: t("removeFailed"),
    send: () => endMembership({ path }),
    done: () => done(t("removed", { name })),
  });
  const same = role === person.role;
  const { roster } = person;
  // 대표가 정한 직위는 막지 않아요. 손님에게는 명부의 구분이 보인다는 것만 알려요.
  const differs = role === "broker" && (!roster || roster.role === "assistant");
  return (
    <Form onSubmit={() => (same ? router.push(back as Route) : change.send())}>
      <Panel
        title={name}
        {...wayOut}
        note={change.line}
        footer={
          <>
            <Button size="l" color="neutral" variant="weak" onPress={() => setAsking(true)}>
              {t("remove")}
            </Button>
            <Button block size="l" type="submit" loading={change.busy}>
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
                    {remove.line}
                    <Button
                      block
                      size="l"
                      color="danger"
                      loading={remove.busy}
                      onPress={() => remove.send()}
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
