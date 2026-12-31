/** @jsxImportSource @perfectory/ui */
"use client";

import { List, ListRow } from "@perfectory/ui";
import gateLoginWords from "@/lib/i18n/messages/gate-login.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { Inquiry } from "../inquiry";
import { Head, LookAround } from "./head";

const useTranslations = translationsFrom(gateLoginWords);

/** 본인인증 기관과 아직 이어지지 않았어요. `until` 은 탈퇴한 회원이 돌아올 수 있는 날이에요. */
export function NotReady({ until }: { readonly until?: string }): React.ReactElement {
  const t = useTranslations("gate.notReady");
  return (
    <>
      <Head
        title={t("title")}
        description={until ? t("until", { day: until }) : t("what")}
        asset={{ icon: "phone", color: "grey" }}
      />
      <List look="plain">
        <ListRow icon="map" title={t("map")} />
        <ListRow icon="person" title={t("login")} />
      </List>
      <LookAround />
      <Inquiry />
    </>
  );
}

/** 가입의 약관이 아직 올라오지 않았어요. */
export function Unpublished(): React.ReactElement {
  const t = useTranslations("gate.unpublished");
  return (
    <>
      <Head
        title={t("title")}
        description={t("what")}
        asset={{ icon: "document", color: "grey" }}
      />
      <LookAround />
      <Inquiry />
    </>
  );
}
