"use client";

import { Button } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";
import { claimRefusal } from "@/lib/members/brokerages";
import { identityRefusal, identityToken, verifyIdentity } from "@/lib/members/identity";
import { type ConsentAction, requiredAllChosen, signUp } from "@/lib/members/membership";
import { API, ROUTES } from "@/lib/routes";
import { TermsChoice } from "./terms-choice";

/**
 * 가입 폼: 필수 약관을 모두 골라야 가입 버튼이 열리고, 선택 약관(마케팅)은 따로 골라요. 본인인증의 사람이 이미 회원이면
 * 이 로그인 수단이 그 회원에 붙었다고 알리고 다시 로그인하게 해요. 그 회원이 탈퇴 처리 중이면 그렇다고 알려요. 그사이
 * 필수 판이 바뀌었으면 서버가 남은 판을 돌려주고, 폼이 그 판으로 다시 물어요. 약관이 아직 게시되지 않았으면 닫혀 있어요.
 */
export function SignUpForm({
  terms: initial,
}: {
  readonly terms: ConsentAction;
}): React.ReactElement {
  const t = useTranslations("membership.signUp");
  const tIdentity = useTranslations("identity");
  const router = useRouter();
  const [terms, setTerms] = useState(initial);
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());
  const [failure, setFailure] = useState<string | null>(null);

  const join = useMutation({
    mutationFn: async (verification: Promise<string | null>) =>
      signUp([...chosen], await identityToken(verification)),
    onMutate: () => setFailure(null),
    // The window was blocked or not finished, or the API refused to start one (`본인인증 준비 중` before NICE's values).
    onError: async (error) => {
      const stopped = identityRefusal(error);
      setFailure(stopped ? tIdentity(stopped) : await claimRefusal(error));
    },
    onSuccess: (result) => {
      if (result.kind === "joined") {
        router.replace(ROUTES.listings.index as Route);
        router.refresh();
      }
      if (result.kind === "consentRequired") {
        setTerms(result.terms);
      }
    },
  });

  function submit(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    // The verification window opens in the click itself, or the browser blocks it.
    join.mutate(verifyIdentity());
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
  if (!terms.published) {
    return (
      <p role="status" className="text-sm text-[var(--color-muted)]">
        {t("unpublished")}
      </p>
    );
  }
  return (
    <form onSubmit={submit} className="flex flex-col gap-6" noValidate>
      <TermsChoice terms={terms} chosen={chosen} onChange={setChosen} />
      {result?.kind === "consentRequired" && (
        <p role="alert" className="text-sm text-[var(--color-error)]">
          {t("termsChanged")}
        </p>
      )}
      {result?.kind === "leaving" && (
        <p role="alert" className="text-sm text-[var(--color-error)]">
          {t("leaving")}
        </p>
      )}
      {(result?.kind === "refused" || join.isError) && (
        <p role="alert" className="text-sm text-[var(--color-error)]">
          {(result?.kind === "refused" && result.message) || failure || t("error")}
        </p>
      )}
      <Button type="submit" disabled={join.isPending || !requiredAllChosen(terms, chosen)}>
        {t("submit")}
      </Button>
    </form>
  );
}
