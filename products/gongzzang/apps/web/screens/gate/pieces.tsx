/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Asset, type AssetProps, Button, Stack, Text, TextButton } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { usePostPage } from "@/lib/http/post-page";
import { identityRefusal } from "@/lib/members/identity";
import { useRefusal } from "@/lib/members/use-refusal";
import { API, ROUTES } from "@/lib/routes";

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
  const { post } = usePostPage();
  return (
    <TextButton size="body-small" color="neutral" onPress={() => post(API.auth.logout)}>
      {children ?? t("logOut")}
    </TextButton>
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
  const { sending, post } = usePostPage();
  return (
    <>
      <Head title={t("title")} description={t("what")} asset={{ icon: "person", color: "grey" }} />
      <Button
        block
        size="l"
        loading={sending}
        onPress={() => post(API.auth.logout, { returnTo: next })}
      >
        {t("again")}
      </Button>
    </>
  );
}
