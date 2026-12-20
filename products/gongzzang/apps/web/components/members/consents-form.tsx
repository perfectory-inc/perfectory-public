"use client";

import { Button } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";
import { answerConsents, type ConsentTerms, requiredAllChosen } from "@/lib/members/membership";
import { ROUTES } from "@/lib/routes";
import { TermsChoice } from "./terms-choice";

/** 다시 묻는 판에 답하는 폼. 필수 판은 동의해야 계속 쓸 수 있고, 고르지 않은 선택 판은 거부로 남아요. */
export function ConsentsForm({
  terms,
}: {
  readonly terms: readonly ConsentTerms[];
}): React.ReactElement {
  const t = useTranslations("membership.consents");
  const router = useRouter();
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());

  const answer = useMutation({
    mutationFn: () =>
      answerConsents(
        terms.map((version) => ({
          terms_id: version.terms_id,
          given: chosen.has(version.terms_id),
        })),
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
