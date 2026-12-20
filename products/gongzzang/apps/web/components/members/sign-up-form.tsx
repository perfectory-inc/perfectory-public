"use client";

import { Button } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";
import { type ConsentTerms, requiredAllChosen, signUp } from "@/lib/members/membership";
import { API, ROUTES } from "@/lib/routes";
import { TermsChoice } from "./terms-choice";

/**
 * 가입 폼: 필수 약관을 모두 골라야 가입 버튼이 열려요. 본인인증의 사람이 이미 회원이면 이 로그인 수단이 그
 * 회원에 붙었다고 알리고 다시 로그인하게 해요. 그 회원이 탈퇴 처리 중이면 그렇다고 알려요.
 */
export function SignUpForm({
  terms,
}: {
  readonly terms: readonly ConsentTerms[];
}): React.ReactElement {
  const t = useTranslations("membership.signUp");
  const router = useRouter();
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());

  const join = useMutation({
    // shortcut: sign-up goes without 본인인증 (the contract's token is optional; asking it before NICE's values exist
    // would refuse every sign-up with 503); the brokerage and business claims ask it. Add `verifyIdentity` here once
    // one person must be one member from the first sign-in.
    mutationFn: () => signUp([...chosen]),
    onSuccess: (result) => {
      if (result.kind === "joined") {
        router.replace(ROUTES.listings.index as Route);
        router.refresh();
      }
    },
  });

  function submit(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    join.mutate();
  }

  const result = join.data;
  if (result?.kind === "linked") {
    // The new sign-in method now belongs to the existing member; signing in again picks that member up.
    return (
      <form action={API.auth.logout} method="POST" className="flex flex-col gap-3">
        <p role="status" className="text-sm text-[var(--color-ink)]">
          {t("linked")}
        </p>
        <Button type="submit">{t("signInAgain")}</Button>
      </form>
    );
  }
  return (
    <form onSubmit={submit} className="flex flex-col gap-6" noValidate>
      <TermsChoice terms={terms} chosen={chosen} onChange={setChosen} />
      {result?.kind === "leaving" && (
        <p role="alert" className="text-sm text-[var(--color-error)]">
          {t("leaving")}
        </p>
      )}
      {(result?.kind === "refused" || join.isError) && (
        <p role="alert" className="text-sm text-[var(--color-error)]">
          {(result?.kind === "refused" && result.message) || t("error")}
        </p>
      )}
      <Button type="submit" disabled={join.isPending || !requiredAllChosen(terms, chosen)}>
        {t("submit")}
      </Button>
    </form>
  );
}
