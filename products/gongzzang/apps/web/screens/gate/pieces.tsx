/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Alert,
  Asset,
  type AssetProps,
  Button,
  ConfirmDialog,
  Stack,
  Text,
  TextButton,
} from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { leave } from "@/lib/auth/account";
import { useLogOut } from "@/lib/auth/log-out";
import { identityRefusal } from "@/lib/members/identity";
import { useRefusal } from "@/lib/members/use-refusal";
import { ROUTES } from "@/lib/routes";

/** 화면의 제목과 그 아래 한마디. */
export function Head({
  title,
  description,
  asset,
}: {
  readonly title: string;
  readonly description?: string | undefined;
  readonly asset?: AssetProps;
}): React.ReactElement {
  return (
    <>
      {asset && <Asset {...asset} />}
      <Stack gap="4">
        <Text as="h1" typography="title">
          {title}
        </Text>
        {description && (
          <Text as="p" typography="body-small" color="tertiary">
            {description}
          </Text>
        )}
      </Stack>
    </>
  );
}

/** 지도로 가는 단추. */
export function LookAround({ soft }: { readonly soft?: boolean }): React.ReactElement {
  const t = useTranslations("gate");
  const router = useRouter();
  return (
    <Button
      block
      size="l"
      {...(soft && { color: "neutral", variant: "weak" })}
      onPress={() => router.push(ROUTES.listings.index as Route)}
    >
      {t("lookAround")}
    </Button>
  );
}

/** 답하지 않고 나가는 길. 로그아웃하면 지도가 열려요. */
export function LogOut({ children }: { readonly children?: string }): React.ReactElement {
  const t = useTranslations("gate");
  const { logOut } = useLogOut();
  return (
    <TextButton size="body-small" color="neutral" onPress={() => logOut()}>
      {children ?? t("logOut")}
    </TextButton>
  );
}

/** 먼저 답할 것이 있는 회원은 「내 정보」를 열지 못해요. 답하지 않아도 여기서 탈퇴할 수 있어요. */
export function Leave(): React.ReactElement {
  const t = useTranslations("me.leave");
  const [asking, setAsking] = useState(false);
  const leaving = useMutation({
    mutationFn: leave,
    onSuccess: (signedOutAt) => window.location.assign(signedOutAt),
  });
  return (
    <>
      <TextButton size="body-small" color="neutral" onPress={() => setAsking(true)}>
        {t("title")}
      </TextButton>
      <ConfirmDialog
        open={asking}
        onClose={() => setAsking(false)}
        title={t("ask.title")}
        description={`${t("ask.what")} ${t("return")}`}
        confirm={t("title")}
        onConfirm={() => leaving.mutate()}
        danger
        loading={leaving.isPending || leaving.isSuccess}
        error={leaving.isError ? t("failed") : undefined}
      />
    </>
  );
}

/** 본인인증이나 그 뒤의 일이 끝나지 않은 이유. */
export function Failure({
  of: error,
  fallback,
}: {
  readonly of: unknown;
  readonly fallback: string;
}): React.ReactElement | null {
  const t = useTranslations("gate.identity");
  const refusal = useRefusal();
  if (!error) return null;
  const stopped = identityRefusal(error);
  return (
    <div role="alert">
      {stopped ? (
        <Alert color="red" icon="warning" title={t(`${stopped}.title`)}>
          {t(`${stopped}.what`)}
        </Alert>
      ) : (
        <Alert color="red" icon="warning">
          {refusal(error, fallback)}
        </Alert>
      )}
    </div>
  );
}

/** 이 로그인이 이미 있던 회원에 이어졌어요. 다시 로그인하면 그 회원으로 들어가 `next` 로 가요. */
export function Linked({ next }: { readonly next: string }): React.ReactElement {
  const t = useTranslations("gate.linked");
  const { sending, logOut } = useLogOut();
  return (
    <>
      <Head title={t("title")} description={t("what")} asset={{ icon: "person", color: "grey" }} />
      <Button block size="l" loading={sending} onPress={() => logOut(next)}>
        {t("again")}
      </Button>
    </>
  );
}
