"use client";

import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";

import { ClaimRefused } from "@/components/members/claim-refused";
import { useRefusal } from "@/components/members/refused";
import { needsIdentity } from "@/lib/members/identity";
import {
  type Claim,
  claim,
  differingFields,
  differsHow,
  ORGANIZATIONS_QUERY_KEY,
} from "@/lib/members/organizations";

/** 신청 하나: 받아졌으면 `onAccepted`, 아니면 다음에 할 일(`refused`)을 폼 아래에 보여요. 신청 목록은 어느 쪽이든 다시 읽혀요. */
export function useClaim(onAccepted: () => void) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: claim,
    onSuccess: (made: Claim) => {
      void queryClient.invalidateQueries({ queryKey: ORGANIZATIONS_QUERY_KEY });
      if (made.state !== "refused") onAccepted();
    },
  });
}

/** 받지 않은 신청의 까닭과 다음에 할 일. 다른 칸은 이름만 말하고 값은 말하지 않아요. */
export function useNextStepWords(): (made: Claim, step: NonNullable<Claim["next_step"]>) => string {
  const t = useTranslations("organization");
  return (made, step) => {
    const differing = differingFields(made);
    if (differing.length === 0) return t(`nextStep.${step}`);
    return differing.some((field) => differsHow(field) === "oneOfThree")
      ? t("nextStep.one_of_three_differs")
      : t("nextStep.fields_differ", {
          fields: differing.map((field) => t(`business.field.${field}`)).join(", "),
        });
  };
}

/** 받지 않은 신청의 다음에 할 일, 또는 신청이 닿지 못한 까닭. */
export function ClaimAnswer({
  claim: { data, error },
}: {
  readonly claim: ReturnType<typeof useClaim>;
}): React.ReactElement | null {
  const t = useTranslations("organization");
  const refusal = useRefusal();
  const words = useNextStepWords();
  if (error) {
    return (
      <ClaimRefused words={refusal(error, t("claimError"))} verifyAgain={needsIdentity(error)} />
    );
  }
  if (!data?.next_step) return null;
  return (
    <ClaimRefused
      words={words(data, data.next_step)}
      verifyAgain={data.next_step === "verify_again"}
    />
  );
}
