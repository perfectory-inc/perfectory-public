/** @jsxImportSource @perfectory/ui */
"use client";

import { useEffect } from "react";
import gateLoginWords from "@/lib/i18n/messages/gate-login.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { IDENTITY_RETURN_CHANNEL } from "@/lib/members/identity";
import { Head } from "./head";

const useTranslations = translationsFrom(gateLoginWords);

/** 본인인증 창의 끝: 거래 번호(취소면 null)를 창을 연 화면에 알리고 창을 닫아요. */
export function IdentityReturned({
  transaction,
}: {
  readonly transaction: string | null;
}): React.ReactElement {
  const t = useTranslations("gate.returned");
  useEffect(() => {
    const channel = new BroadcastChannel(IDENTITY_RETURN_CHANNEL);
    channel.postMessage(transaction);
    channel.close();
    window.close();
  }, [transaction]);
  return <Head title={t("title")} description={t("what")} asset={{ icon: "check" }} />;
}
