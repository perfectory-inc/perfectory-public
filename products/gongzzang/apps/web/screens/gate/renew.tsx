/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConsentAction } from "@perfectory/platform/member";
import { Alert, Button, Form } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useState } from "react";
import { answerTerms, chosenOf } from "@/lib/data/membership";
import gateLoginWords from "@/lib/i18n/messages/gate-login.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { Agree } from "./agree";
import { Head } from "./head";
import { LogOut } from "./pieces";

const useTranslations = translationsFrom(gateLoginWords);

/** 가입의 필수 약관이 중대하게 바뀌면 다음 로그인 때 다시 물어요. */
export function Renew({
  terms,
  next,
}: {
  readonly terms: ConsentAction;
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
            {t("failed")}
          </Alert>
        </div>
      )}
      <Button block size="l" type="submit" loading={answer.isPending || answer.isSuccess}>
        {t("submit")}
      </Button>
      <LogOut>{t("logOut")}</LogOut>
    </Form>
  );
}
