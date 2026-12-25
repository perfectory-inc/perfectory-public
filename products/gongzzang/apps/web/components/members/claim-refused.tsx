"use client";

import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { IdentityGate } from "@/components/members/identity-gate";
import { IdentityRecordForm } from "@/components/members/identity-record-form";
import { Inquiry } from "@/components/members/inquiry";
import { fetchMembership } from "@/lib/members/membership";

/**
 * 신청이나 합류가 안 된 까닭과 다음에 할 일. 본인인증은 한 사람에 한 번이라, 남긴 이름이 없거나 바뀐 때(`verifyAgain`)만
 * 이 자리에서 다시 하고 적은 칸은 그대로 둬요. 폼 안에 폼을 둘 수 없어 신청 폼 밖에 놓아요.
 */
export function ClaimRefused({
  words,
  verifyAgain,
}: {
  readonly words: string;
  readonly verifyAgain: boolean;
}): React.ReactElement {
  const t = useTranslations("identity.record");
  const [verified, setVerified] = useState(false);
  const membership = useQuery({
    queryKey: ["membership"],
    queryFn: fetchMembership,
    enabled: verifyAgain,
    retry: false,
  });
  if (verified) {
    return (
      <p role="status" className="text-sm text-ink">
        {t("verified")}
      </p>
    );
  }
  return (
    <div className="flex flex-col gap-3">
      <p role="alert" className="text-sm text-error">
        {words}
      </p>
      {verifyAgain && !membership.isPending && (
        <IdentityGate ready={membership.data?.terms.identity_ready ?? true}>
          <IdentityRecordForm onVerified={() => setVerified(true)} />
        </IdentityGate>
      )}
      <Inquiry />
    </div>
  );
}
