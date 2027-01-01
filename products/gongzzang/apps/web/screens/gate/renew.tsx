/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConsentAction } from "@perfectory/platform/member";
import { Button, Form } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { answerTerms, chosenOf, type ReturnDays } from "@/lib/data/membership";
import { useSend } from "@/lib/send";
import { Agree } from "./agree";
import { Leave } from "./leave";
import { Head, LogOut } from "./pieces";

/** 가입의 필수 약관이 중대하게 바뀌면 다음 로그인 때 다시 물어요. */
export function Renew({
  terms,
  days,
  next,
}: {
  readonly terms: ConsentAction;
  readonly days: ReturnDays;
  readonly next: string;
}): React.ReactElement {
  const t = useTranslations("gate.renew");
  const router = useRouter();
  const [on, setOn] = useState<ReadonlySet<string>>(new Set());
  const answer = useSend({
    shows: "after",
    leaves: true,
    tells: "here",
    failed: t("failed"),
    send: () => answerTerms(chosenOf(terms, on).map((terms_id) => ({ terms_id, given: true }))),
    done: () => {
      router.replace(next as Route);
      router.refresh();
    },
  });
  return (
    <Form onSubmit={() => answer.send()}>
      <Head title={t("title")} description={t("what")} />
      <Agree terms={terms} on={on} onChange={setOn} />
      {answer.alert}
      <Button block size="l" type="submit" loading={answer.busy}>
        {t("submit")}
      </Button>
      <LogOut>{t("logOut")}</LogOut>
      <Leave days={days} />
    </Form>
  );
}
