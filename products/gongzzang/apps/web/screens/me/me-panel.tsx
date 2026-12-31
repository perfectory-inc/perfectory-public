/** @jsxImportSource @perfectory/ui */
"use client";

import { meOptions } from "@perfectory/platform/member/query";
import {
  Button,
  ConfirmDialog,
  IconButton,
  List,
  ListRow,
  Panel,
  PanelSection,
  Result,
  Skeleton,
  Stack,
  Text,
  TextButton,
  toast,
  useNarrow,
} from "@perfectory/ui";
import { useMutation, useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import { usePathname, useRouter } from "next/navigation";
import { useState } from "react";
import { signOutEverywhere } from "@/lib/auth/account";
import { useLogOut } from "@/lib/auth/log-out";
import meWords from "@/lib/i18n/messages/me.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { useInquiryAddress } from "@/lib/inquiry";
import { phoneText } from "@/lib/members/phone-text";
import { ROUTES } from "@/lib/routes";
import { HeldNote } from "../frame/held";
import { useMembership } from "../frame/member";
import { Failure } from "../gate/pieces";
import { BusinessCards } from "./business-cards";
import { useIdentityAgain } from "./identity-again";
import { useAlias } from "./use-alias";
import { useOffice } from "./use-business";

const useTranslations = translationsFrom(meWords);

/** 내 정보의 첫 판: 누구인지, 어디 소속인지, 바꾸고 나가는 길. */
export function MePanel(): React.ReactElement {
  const t = useTranslations("me");
  const router = useRouter();
  const narrow = useNarrow();
  const office = useOffice();
  const identity = useIdentityAgain(() => toast(t("identity.done")));
  // 사무소 사람은 사무소 이름으로 대화해요.
  const alias = useAlias("mine", !office);
  return (
    <Panel
      title={t("title")}
      {...(!narrow && { onClose: () => router.push(ROUTES.listings.index as Route) })}
      actions={
        narrow && (
          <IconButton
            icon="bell"
            label={t("notifications")}
            onPress={() => router.push(ROUTES.me.notifications as Route)}
          />
        )
      }
      ask={alias.ask ?? identity.ask}
    >
      <Contact />
      <HeldNote />
      <BusinessCards />
      {narrow && !office && (
        <PanelSection>
          <List>
            <ListRow
              icon="search"
              title={t("help.title")}
              note={t("help.note")}
              href={ROUTES.me.help}
            />
          </List>
        </PanelSection>
      )}
      <PanelSection>
        <Stack gap="12">
          <Failure of={identity.error} fallback={t("identity.failed")} />
          <Settings alias={alias.row} onIdentity={identity.verify} />
        </Stack>
      </PanelSection>
      <PanelSection>
        <Ways />
      </PanelSection>
    </Panel>
  );
}

function Contact(): React.ReactElement {
  const t = useTranslations("me");
  const mine = useQuery(meOptions());
  if (mine.isLoadingError) {
    return (
      <PanelSection>
        <Result
          failed
          title={t("loadFailed")}
          action={
            <Button
              size="s"
              color="neutral"
              variant="weak"
              loading={mine.isFetching}
              onPress={() => void mine.refetch()}
            >
              {t("reload")}
            </Button>
          }
        />
      </PanelSection>
    );
  }
  const contact = mine.data?.contact;
  return (
    <PanelSection>
      {mine.isPending ? (
        <Stack gap="4">
          <Skeleton />
          <Skeleton />
          <Skeleton />
        </Stack>
      ) : (
        <Stack>
          <Text as="h3" typography="title">
            {contact?.name ?? t("noName")}
          </Text>
          {[contact?.email, phoneText(contact?.phone)].filter(Boolean).map((line) => (
            <Text key={line} as="p" typography="body-small" color="tertiary">
              {line}
            </Text>
          ))}
        </Stack>
      )}
    </PanelSection>
  );
}

function Settings({
  alias,
  onIdentity,
}: {
  readonly alias: React.ReactNode;
  readonly onIdentity: () => void;
}): React.ReactElement {
  const t = useTranslations("me");
  const path = usePathname();
  const inquiry = useInquiryAddress();
  const membership = useMembership();
  const ready = membership?.terms.identity_ready ?? false;
  return (
    <List>
      {alias}
      <ListRow
        icon="lock"
        title={t("signIn.title")}
        note={t("signIn.note")}
        href={`${ROUTES.loginPassword}?${new URLSearchParams({ returnTo: ROUTES.me.index })}`}
      />
      <ListRow
        icon="person"
        title={t("identity.title")}
        note={t(ready ? "identity.note" : "identity.notReady")}
        {...(ready && { onPress: onIdentity })}
      />
      <ListRow
        icon="document"
        title={t("terms.title")}
        href={ROUTES.me.terms}
        current={path === ROUTES.me.terms}
      />
      {inquiry && (
        <ListRow icon="chat" title={t("inquiry")} note={inquiry} href={`mailto:${inquiry}`} />
      )}
    </List>
  );
}

/** 로그아웃, 모든 기기에서 로그아웃, 탈퇴. */
function Ways(): React.ReactElement {
  const t = useTranslations("me.out");
  const { logOut } = useLogOut();
  const [asking, setAsking] = useState(false);
  const everywhere = useMutation({
    mutationFn: signOutEverywhere,
    onSuccess: (signedOutAt) => window.location.assign(signedOutAt),
  });
  return (
    <Stack row wrap gap="16">
      <TextButton size="body-small" color="neutral" onPress={() => logOut()}>
        {t("here")}
      </TextButton>
      <TextButton size="body-small" color="neutral" onPress={() => setAsking(true)}>
        {t("everywhere")}
      </TextButton>
      <TextButton size="body-small" color="neutral" href={ROUTES.me.leave}>
        {t("leave")}
      </TextButton>
      <ConfirmDialog
        open={asking}
        onClose={() => setAsking(false)}
        title={t("ask.title")}
        description={t("ask.what")}
        confirm={t("ask.confirm")}
        cancel={t("ask.close")}
        onConfirm={() => everywhere.mutate()}
        loading={everywhere.isPending || everywhere.isSuccess}
        error={everywhere.isError ? t("ask.failed") : undefined}
      />
    </Stack>
  );
}
