"use client";

import { Button, Dialog, DialogContent, DialogDescription, DialogTitle } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useCallback, useState } from "react";
import { answerConsents, type ConsentAction, requiredAllChosen } from "@/lib/members/membership";
import { TermsChoice } from "./terms-choice";

/**
 * 동의 게이트의 화면: 행동의 API 가 `consent-required` 로 거절하면 그 자리에서 남은 판을 창으로 물어요. 쓰는 곳은
 * `withConsent(() => 요청, gate.ask)` 로 보내고 `gate.dialog` 를 그려요. 동의하면 같은 요청이 한 번 다시 가요.
 */
export function useConsentGate(): {
  readonly ask: (terms: ConsentAction) => Promise<boolean>;
  readonly dialog: React.ReactElement | null;
} {
  const [asking, setAsking] = useState<{
    readonly terms: ConsentAction;
    readonly answer: (agreed: boolean) => void;
  } | null>(null);
  const ask = useCallback(
    (terms: ConsentAction) =>
      new Promise<boolean>((resolve) => setAsking({ terms, answer: resolve })),
    [],
  );
  const dialog = asking && (
    <ConsentDialog
      terms={asking.terms}
      onAnswer={(agreed) => {
        asking.answer(agreed);
        setAsking(null);
      }}
    />
  );
  return { ask, dialog };
}

function ConsentDialog({
  terms,
  onAnswer,
}: {
  readonly terms: ConsentAction;
  readonly onAnswer: (agreed: boolean) => void;
}): React.ReactElement {
  const t = useTranslations("membership.gate");
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());
  const agree = useMutation({
    mutationFn: () =>
      answerConsents(
        [...terms.required, ...terms.offered]
          .filter((version) => chosen.has(version.terms_id))
          .map((version) => ({ terms_id: version.terms_id, given: true })),
      ),
    onSuccess: () => onAnswer(true),
  });
  return (
    <Dialog open onOpenChange={(open) => !open && onAnswer(false)}>
      <DialogContent closeLabel={t("close")}>
        <DialogTitle className="text-lg font-semibold">{t("title")}</DialogTitle>
        <DialogDescription className="text-sm text-[var(--color-muted)]">
          {t("description")}
        </DialogDescription>
        <TermsChoice terms={terms} chosen={chosen} onChange={setChosen} />
        {agree.isError && (
          <p role="alert" className="text-sm text-[var(--color-error)]">
            {t("error")}
          </p>
        )}
        <Button
          type="button"
          disabled={agree.isPending || !requiredAllChosen(terms, chosen)}
          onClick={() => agree.mutate()}
        >
          {t("submit")}
        </Button>
      </DialogContent>
    </Dialog>
  );
}
