"use client";

import { Button } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";
import { answerConsents, type ConsentAction, requiredAllChosen } from "@/lib/members/membership";
import { ROUTES } from "@/lib/routes";
import { TermsChoice } from "./terms-choice";

/** 가입의 필수 판이 중대하게 바뀌면 다음 로그인 때 다시 묻는 폼. 필수 판은 동의해야 계속 쓰고, 선택 판은 고른 것만 남아요. */
export function ConsentsForm({ terms }: { readonly terms: ConsentAction }): React.ReactElement {
  const t = useTranslations("membership.consents");
  const router = useRouter();
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());

  const answer = useMutation({
    mutationFn: () =>
      answerConsents(
        [...terms.required, ...terms.offered]
          .filter((version) => chosen.has(version.terms_id))
          .map((version) => ({ terms_id: version.terms_id, given: true })),
      ),
    onSuccess: () => {
      router.replace(ROUTES.listings.index as Route);
      router.refresh();
    },
  });

  function submit(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    answer.mutate();
  }

  return (
    <form onSubmit={submit} className="flex flex-col gap-6" noValidate>
      <TermsChoice terms={terms} chosen={chosen} onChange={setChosen} />
      {answer.isError && (
        <p role="alert" className="text-sm text-[var(--color-error)]">
          {t("error")}
        </p>
      )}
      <Button type="submit" disabled={answer.isPending || !requiredAllChosen(terms, chosen)}>
        {t("submit")}
      </Button>
    </form>
  );
}
