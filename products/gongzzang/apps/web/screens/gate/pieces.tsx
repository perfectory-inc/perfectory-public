/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, TextButton } from "@perfectory/ui";
import { useLogOut } from "@/lib/auth/log-out";
import gateIdentityWords from "@/lib/i18n/messages/gate-identity.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { identityRefusal } from "@/lib/members/identity";
import { useRefusal } from "@/lib/members/use-refusal";
import { Head } from "./head";

const useTranslations = translationsFrom(gateIdentityWords);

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
