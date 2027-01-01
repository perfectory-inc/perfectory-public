/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConsentAction } from "@perfectory/platform/member";
import { Button, Form } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { refusalOf } from "@/lib/api/refusal";
import { chosenOf, signUp, verifyMe } from "@/lib/data/membership";
import { identityToken } from "@/lib/members/identity";
import { useSend } from "@/lib/send";
import { Agree } from "./agree";
import { NotReady, Unpublished } from "./not-ready";
import { Failure, Head, Linked, LogOut } from "./pieces";

/** 다른 회사의 계정으로 처음 들어온 사람의 가입: 약관에 동의하고 본인인증하면 끝나요. */
export function SignUp({
  terms,
  next,
}: {
  readonly terms: ConsentAction;
  /** 가입한 뒤 갈 곳. */
  readonly next: string;
}): React.ReactElement {
  const t = useTranslations("gate.signUp");
  const router = useRouter();
  const [on, setOn] = useState<ReadonlySet<string>>(new Set());
  const join = useSend({
    shows: "after",
    leaves: true,
    tells: "apart",
    send: async (verification: Promise<string | null>) =>
      signUp(chosenOf(terms, on), await identityToken(verification)),
    done: (result) => {
      if (result === "linked") return;
      router.replace(next as Route);
      router.refresh();
    },
    refused: (error) => {
      // 그사이 판이 바뀌었으면 지금의 판을 다시 읽어 물어요.
      if (String(refusalOf(error).code).startsWith("consent_")) router.refresh();
    },
  });

  if (join.answer === "linked") return <Linked next={next} />;
  if (!terms.identity_ready || !terms.published) {
    return (
      <>
        {terms.identity_ready ? <Unpublished /> : <NotReady />}
        <LogOut />
      </>
    );
  }
  return (
    // 본인인증 창은 누른 그 자리에서 열어야 브라우저가 막지 않아요.
    <Form onSubmit={() => join.send(verifyMe())}>
      <Head title={t("title")} description={t("what")} />
      <Agree terms={terms} on={on} onChange={setOn} />
      <Failure of={join.error} fallback={t("failed")} />
      <Button block size="l" type="submit" loading={join.busy}>
        {t("submit")}
      </Button>
      <LogOut />
    </Form>
  );
}
