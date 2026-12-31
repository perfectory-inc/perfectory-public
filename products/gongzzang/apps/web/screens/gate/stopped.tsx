/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, Stack, Text, TextButton } from "@perfectory/ui";
import { useLogOut } from "@/lib/auth/log-out";
import gateWords from "@/lib/i18n/messages/gate.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { Inquiry } from "../inquiry";
import { Head, LookAround } from "./head";

const useTranslations = translationsFrom(gateWords);

/** 한 주소에서 1분 동안 너무 많이 왔어요. `to` 는 다시 할 곳이에요. */
export function Busy({ to }: { readonly to: string }): React.ReactElement {
  const t = useTranslations("gate.busy");
  return (
    <>
      <Head title={t("title")} description={t("what")} asset={{ icon: "refresh", color: "grey" }} />
      {/* 다시 할 곳이 화면이 아니라 로그인의 돌아오는 길일 수도 있어 통째로 열어요. */}
      <Button block size="l" onPress={() => window.location.assign(to)}>
        {t("again")}
      </Button>
    </>
  );
}

export function Forbidden(): React.ReactElement {
  const t = useTranslations("gate.forbidden");
  const { logOut } = useLogOut();
  return (
    <>
      <Head title={t("title")} description={t("what")} asset={{ icon: "lock", color: "grey" }} />
      <LookAround />
      <TextButton size="body-small" color="neutral" onPress={() => logOut()}>
        {t("other")}
      </TextButton>
    </>
  );
}

export function Missing(): React.ReactElement {
  const t = useTranslations("gate.missing");
  return (
    <>
      <Head title={t("title")} description={t("what")} asset={{ icon: "search", color: "grey" }} />
      <LookAround />
    </>
  );
}

/** 화면이 열리다 멈췄어요. 서비스가 답하지 않아 물을 것을 읽지 못한 화면도 같은 말을 해요. */
export function Broken({
  number,
}: {
  /** 문의할 때 말할 번호예요. */
  readonly number: string | undefined;
}): React.ReactElement {
  const t = useTranslations("gate.broken");
  const shown = number && t("number", { number });
  return (
    <>
      <Head title={t("title")} description={t("what")} asset={{ icon: "warning", color: "grey" }} />
      {shown && (
        <Text as="p" typography="body-small" color="tertiary">
          {shown}
        </Text>
      )}
      {/* 배포로 없어진 옛 조각은 Next 의 retry 로는 다시 받지 못해요. */}
      <Button block size="l" onPress={() => location.reload()}>
        {t("again")}
      </Button>
      <Stack row between>
        <TextButton size="body-small" color="neutral" href={ROUTES.listings.index}>
          {t("home")}
        </TextButton>
        <Inquiry {...(shown && { subject: shown })} />
      </Stack>
    </>
  );
}
