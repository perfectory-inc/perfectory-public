"use client";

import { Button, Field, Input, type InputProps, NativeSelect } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { ClaimAnswer, useClaim } from "@/components/organizations/claim-form";
import { PaperUpload } from "@/components/organizations/paper-upload";
import { RadioCards } from "@/components/organizations/radio-cards";
import {
  type BusinessField,
  businessClaimOf,
  type CertificateReading,
  certificateHelps,
  differingFields,
  differsHow,
  formatDay,
  isUnsure,
  lacks,
  valuesOf,
} from "@/lib/members/organizations";

/** 칸의 차례와 모양. 상한은 회원 서비스가 받는 길이예요. */
const FIELDS: readonly { field: BusinessField; input: InputProps }[] = [
  { field: "registration_number", input: { inputMode: "numeric", placeholder: "000-00-00000" } },
  { field: "trade_name", input: { maxLength: 200 } },
  { field: "representative_name", input: { maxLength: 50 } },
  { field: "opened_on", input: { type: "date" } },
  { field: "address", input: { maxLength: 300 } },
  { field: "sector", input: { maxLength: 100 } },
  { field: "item", input: { maxLength: 100 } },
  { field: "corporate_registration_number", input: { inputMode: "numeric", maxLength: 14 } },
];

/**
 * 사업자등록증의 값으로 신청해요. 잘 읽힌 값은 카드로 보여 주고, 흐리게 읽혔거나 빠진 칸만 열어요. 읽은 것이 없으면
 * (`reading` 이 null) 모든 칸을 열어요.
 */
export function BusinessForm({
  reading,
  certificateId,
  onAccepted,
}: {
  readonly reading: CertificateReading | null;
  /** 올린 등록증. 직원이 신청과 함께 봐요. */
  readonly certificateId: string | null;
  readonly onAccepted: () => void;
}): React.ReactElement {
  const t = useTranslations("organization.business");
  const [values, setValues] = useState(() => valuesOf(reading));
  // Chosen once: a field does not close under the hand that fills it in.
  const [open, setOpen] = useState<readonly BusinessField[]>(() => {
    const read = valuesOf(reading);
    return FIELDS.map(({ field }) => field).filter(
      (field) =>
        reading === null ||
        isUnsure(reading, field) ||
        lacks(read, field) ||
        (field === "representative_name" && reading.representatives_missing),
    );
  });
  const [delegated, setDelegated] = useState(false);
  const [powerOfAttorney, setPowerOfAttorney] = useState<string | null>(null);
  const [sealCertificate, setSealCertificate] = useState<string | null>(null);
  const claim = useClaim(onAccepted);
  const differing = differingFields(claim.data);

  const names = reading?.representatives ?? [];
  const settled = FIELDS.filter(({ field }) => !open.includes(field) && values[field] !== "");
  const papers =
    powerOfAttorney && sealCertificate
      ? { power_of_attorney_id: powerOfAttorney, seal_certificate_id: sealCertificate }
      : null;
  const ready = FIELDS.every(({ field }) => !lacks(values, field)) && (!delegated || papers);

  return (
    <div className="flex flex-col gap-4">
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          claim.mutate(
            businessClaimOf(values, {
              ...(certificateId && { certificate_id: certificateId }),
              ...(delegated && papers && { delegated: papers }),
            }),
            { onSuccess: (made) => setOpen((now) => [...now, ...differingFields(made)]) },
          );
        }}
      >
        <header>
          <h2 className="text-lg font-semibold text-ink">{t(reading ? "check" : "write")}</h2>
          <p className="mt-1 text-sm text-muted">{t(reading ? "checkHint" : "asWritten")}</p>
        </header>
        {settled.length > 0 && (
          <section
            aria-label={t("read")}
            className="flex flex-col gap-3 rounded-md border border-hairline p-4"
          >
            <div className="flex items-center justify-between gap-3">
              <h3 className="font-semibold text-ink">{t("read")}</h3>
              <Button
                type="button"
                variant="link"
                className="px-0"
                onClick={() => setOpen(FIELDS.map(({ field }) => field))}
              >
                {t("edit")}
              </Button>
            </div>
            <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
              {settled.map(({ field }) => (
                <div key={field} className="contents">
                  <dt className="text-muted">{t(`field.${field}`)}</dt>
                  <dd className="text-ink">
                    {field === "opened_on" ? formatDay(values[field]) : values[field]}
                  </dd>
                </div>
              ))}
            </dl>
          </section>
        )}
        {FIELDS.filter(({ field }) => open.includes(field)).map(({ field, input }) => (
          <Field
            key={field}
            id={`business-${field}`}
            label={t(`field.${field}`)}
            hint={hintOf(field)}
            error={wrongWith(field)}
          >
            {(control) => {
              const write = {
                ...control,
                value: values[field],
                onChange: (event: { target: { value: string } }) =>
                  setValues((now) => ({ ...now, [field]: event.target.value })),
              };
              return field === "representative_name" && names.length > 1 ? (
                <NativeSelect {...write}>
                  <option value="">{t("whichRepresentative")}</option>
                  {names.map((name) => (
                    <option key={name} value={name}>
                      {name}
                    </option>
                  ))}
                </NativeSelect>
              ) : (
                <Input {...input} {...write} autoComplete="off" />
              );
            }}
          </Field>
        ))}
        <RadioCards
          name="business-who"
          legend={t("who")}
          options={[
            { value: "representative", label: t("representative") },
            { value: "delegate", label: t("delegate") },
          ]}
          chosen={delegated ? "delegate" : "representative"}
          onChoose={(who) => setDelegated(who === "delegate")}
        />
        {delegated && (
          <div className="flex flex-col gap-2">
            <PaperUpload
              kind="power_of_attorney"
              label={t("powerOfAttorney")}
              uploaded={powerOfAttorney !== null}
              onUploaded={setPowerOfAttorney}
            />
            <PaperUpload
              kind="seal_certificate"
              label={t("sealCertificate")}
              hint={t("sealCertificateHint")}
              uploaded={sealCertificate !== null}
              onUploaded={setSealCertificate}
            />
            <p className="text-sm text-muted">{t("masked")}</p>
          </div>
        )}
        <Button type="submit" className="h-12" disabled={claim.isPending || !ready}>
          {t("submit")}
        </Button>
      </form>
      <ClaimAnswer claim={claim} />
      {certificateId === null && certificateHelps(differing) && (
        <p className="text-sm font-medium text-ink">{t("certificateHelps")}</p>
      )}
    </div>
  );

  function wrongWith(field: BusinessField): string | undefined {
    if (differing.includes(field)) return t(differsHow(field));
    return isUnsure(reading, field) ? t("unsure") : undefined;
  }

  function hintOf(field: BusinessField): string | undefined {
    if (field !== "representative_name") return undefined;
    if (reading?.representatives_missing) return t("representativesMissing");
    return delegated ? t("representativeOfPapers") : t("representativeVerified");
  }
}
