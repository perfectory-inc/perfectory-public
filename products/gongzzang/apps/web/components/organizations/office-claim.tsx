"use client";

import { Button, Field, Input } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { ClaimAnswer, useClaim } from "@/components/organizations/claim-form";

/** 중개사무소의 대표가 등록번호와 본인인증한 이름으로 인증해요. */
export function OfficeClaim({
  onAccepted,
}: {
  readonly onAccepted: () => void;
}): React.ReactElement {
  const t = useTranslations("organization.office");
  const [registrationNumber, setRegistrationNumber] = useState("");
  const [representativeName, setRepresentativeName] = useState("");
  const claim = useClaim(onAccepted);

  return (
    <div className="flex flex-col gap-4">
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          claim.mutate({
            kind: "brokerage",
            registration_number: registrationNumber.trim(),
            representative_name: representativeName.trim(),
          });
        }}
      >
        <p className="text-sm text-muted">{t("identity")}</p>
        <Field id="office-registration" label={t("registration")}>
          {(control) => (
            <Input
              {...control}
              required
              maxLength={64}
              value={registrationNumber}
              onChange={(event) => setRegistrationNumber(event.target.value)}
            />
          )}
        </Field>
        <Field id="office-representative" label={t("representativeName")}>
          {(control) => (
            <Input
              {...control}
              required
              maxLength={50}
              autoComplete="off"
              value={representativeName}
              onChange={(event) => setRepresentativeName(event.target.value)}
            />
          )}
        </Field>
        <Button
          type="submit"
          disabled={
            claim.isPending || registrationNumber.trim() === "" || representativeName.trim() === ""
          }
        >
          {t("submit")}
        </Button>
      </form>
      <ClaimAnswer claim={claim} />
    </div>
  );
}
