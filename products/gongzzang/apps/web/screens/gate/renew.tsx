/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConsentAction } from "@perfectory/platform/member";
import { Alert, Button, Form } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { notDone } from "@/lib/api/not-done";
import { answerTerms, chosenOf, type ReturnDays } from "@/lib/data/membership";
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
  const answer = useMutation({
    mutationFn: () =>
      answerTerms(chosenOf(terms, on).map((terms_id) => ({ terms_id, given: true }))),
    onSuccess: () => {
      router.replace(next as Route);
      router.refresh();
    },
  });
  return (
    <Form onSubmit={() => answer.mutate()}>
      <Head title={t("title")} description={t("what")} />
      <Agree terms={terms} on={on} onChange={setOn} />
      {answer.isError && (
        <div role="alert">
          <Alert color="red" icon="warning">
            {notDone(answer.error, t("failed"))}
          </Alert>
        </div>
      )}
      <Button block size="l" type="submit" loading={answer.isPending || answer.isSuccess}>
        {t("submit")}
      </Button>
      <LogOut>{t("logOut")}</LogOut>
      <Leave days={days} />
    </Form>
  );
}
