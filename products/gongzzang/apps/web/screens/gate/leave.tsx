/** @jsxImportSource @perfectory/ui */
"use client";

import { ConfirmDialog, TextButton } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { leave } from "@/lib/auth/account";
import type { ReturnDays } from "@/lib/data/membership";
import { useSend } from "@/lib/send";

/** 먼저 답할 것이 있는 회원은 「내 정보」를 열지 못해요. 답하지 않아도 여기서 탈퇴할 수 있어요. */
export function Leave({ days }: { readonly days: ReturnDays }): React.ReactElement {
  const t = useTranslations("me.leave");
  const [asking, setAsking] = useState(false);
  const leaving = useSend({
    shows: "after",
    leaves: true,
    tells: "here",
    failed: t("failed"),
    send: leave,
    done: (signedOutAt) => window.location.assign(signedOutAt),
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
        description={`${t("ask.what")} ${t("return", { days })}`}
        confirm={t("title")}
        onConfirm={() => leaving.send()}
        danger
        loading={leaving.busy}
        error={leaving.said}
      />
    </>
  );
}
