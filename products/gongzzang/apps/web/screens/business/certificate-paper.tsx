/** @jsxImportSource @perfectory/ui */
"use client";

import { formatDay } from "@perfectory/korean";
import { useTranslations } from "next-intl";
import type { BusinessField, BusinessValues } from "@/lib/data/business";
import { PaperDoc } from "@/parts/paper-doc";
import { FIELDS } from "./fields";

/** 화면에 보일 칸의 값. */
export const shownValue = (values: BusinessValues, field: BusinessField): string =>
  field === "opened_on" && values.opened_on ? formatDay(values.opened_on) : values[field];

/** 등록증을 줄로 옮겨 그린 것. 값이 없으면 어떤 서류인지 보이는 빈 서류예요. */
export function CertificatePaper({
  values,
  lit,
  reading = false,
}: {
  readonly values: BusinessValues | null;
  /** 지금 맞춰 볼 칸. */
  readonly lit?: readonly BusinessField[];
  readonly reading?: boolean;
}): React.ReactElement {
  const t = useTranslations("business");
  return (
    <PaperDoc
      title={t("certificate.name")}
      label={t(values ? "certificate.reading.paper" : "certificate.like")}
      reading={reading}
      lit={lit?.map((field) => t(`field.${field}`)) ?? []}
      lines={FIELDS.filter(
        // 개인사업자의 등록증에는 법인등록번호가 없어요.
        ({ field }) =>
          field !== "corporate_registration_number" || values?.corporate_registration_number,
      ).map(({ field }) => ({
        name: t(`field.${field}`),
        value: values ? shownValue(values, field) : "",
      }))}
    />
  );
}
