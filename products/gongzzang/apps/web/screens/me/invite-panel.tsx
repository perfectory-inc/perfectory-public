/** @jsxImportSource @perfectory/ui */
"use client";

import type { Invite } from "@perfectory/platform/member";
import {
  inviteOptions,
  inviteQueryKey,
  remakeInviteMutation,
} from "@perfectory/platform/member/query";
import {
  Button,
  InfoList,
  List,
  ListRow,
  Panel,
  PanelSection,
  Stack,
  Text,
  toast,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { formatDay, inviteLink } from "@/lib/data/business";
import businessPeopleWords from "@/lib/i18n/messages/business-people.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { useRefusal } from "@/lib/members/use-refusal";
import { ROUTES } from "@/lib/routes";
import { WaitingPanel } from "./waiting-panel";
import { useWayOut } from "./way-out";

const useTranslations = translationsFrom(businessPeopleWords);

/** 사무소로 부르는 링크. 복사해 건네고, 새었다 싶으면 새로 만들어요(앞의 링크는 바로 끝나요). */
export function InvitePanel({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("business.invite");
  const invite = useQuery(inviteOptions({ path: { organization_id: id } }));
  if (invite.data) return <One id={id} invite={invite.data} />;
  return (
    <WaitingPanel
      title={t("title")}
      back={ROUTES.me.organization(id)}
      read={{
        loading: invite.isPending || invite.isFetching,
        failed: invite.isError,
        again: () => void invite.refetch(),
      }}
    />
  );
}

function One({
  id,
  invite: { code, expires_at },
}: {
  readonly id: string;
  readonly invite: Invite;
}): React.ReactElement {
  const t = useTranslations("business.invite");
  const wayOut = useWayOut(ROUTES.me.organization(id));
  const refusal = useRefusal();
  const queryClient = useQueryClient();
  const [asking, setAsking] = useState(false);
  const [notCopied, setNotCopied] = useState(false);
  const link = inviteLink(window.location.origin, code);
  const path = { organization_id: id };
  const remake = useMutation({
    ...remakeInviteMutation(),
    onSuccess: (made) => {
      queryClient.setQueryData(inviteQueryKey({ path }), made);
      setAsking(false);
      toast(t("remade"));
    },
  });
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(link);
      setNotCopied(false);
      toast(t("copied"));
    } catch {
      setNotCopied(true);
    }
  };
  return (
    <Panel
      title={t("title")}
      {...wayOut}
      note={
        notCopied && (
          <Text as="p" typography="body-small" color="danger" role="alert">
            {t("copyFailed")}
          </Text>
        )
      }
      footer={
        <>
          <Button size="l" color="neutral" variant="weak" onPress={() => setAsking(true)}>
            {t("remake")}
          </Button>
          <Button block size="l" onPress={() => void copy()}>
            {t("copy")}
          </Button>
        </>
      }
      ask={
        asking
          ? {
              title: t("ask.title"),
              description: t("ask.what"),
              onClose: () => setAsking(false),
              children: (
                <Stack gap="8">
                  {remake.isError && (
                    <Text as="p" typography="body-small" color="danger" role="alert">
                      {refusal(remake.error, t("ask.failed"))}
                    </Text>
                  )}
                  <Button
                    block
                    size="l"
                    loading={remake.isPending}
                    onPress={() => remake.mutate({ path })}
                  >
                    {t("remake")}
                  </Button>
                  <Button
                    block
                    size="l"
                    color="neutral"
                    variant="weak"
                    onPress={() => setAsking(false)}
                  >
                    {t("ask.keep")}
                  </Button>
                </Stack>
              ),
            }
          : undefined
      }
    >
      <PanelSection look="question" title={t("send")} description={t("what")}>
        <InfoList
          rows={[
            [t("link"), link.replace(/^https?:\/\//, "")],
            [t("until"), formatDay(expires_at)],
          ]}
        />
        <List look="plain">
          <ListRow icon="person" title={t("byList")} note={t("byListNote")} />
          <ListRow icon="lock" title={t("onlyOurs")} note={t("onlyOursNote")} />
        </List>
      </PanelSection>
    </Panel>
  );
}
