/** @jsxImportSource @perfectory/ui */
"use client";

import type { CertificateReading, Claim } from "@perfectory/platform/member";
import { Button, List, ListRow, Stack } from "@perfectory/ui";
import { useMemo, useState } from "react";
import {
  type BusinessField,
  type BusinessValues,
  differingFields,
  differsHow,
  isUnsure,
  valuesOf,
} from "@/lib/data/business";
import businessWords from "@/lib/i18n/messages/business.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { useInquiryAddress } from "@/lib/inquiry";
import { CertificatePaper, shownValue } from "./certificate-paper";
import { type ClaimCall, NotSent } from "./person-step";
import { StepPanel } from "./step-panel";
import { ValueField } from "./value-field";

const useTranslations = translationsFrom(businessWords);

const plain = (value: string) => value.replace(/[\s-]/g, "");

/**
 * 국세청은 번호·개업일·대표자를 묶어 맞는지만 말해요. 그래서 등록증에서 읽은 값과 견줘 아는 만큼만 말해요:
 * `differs` 는 등록증과 다르게 적은 칸, `same` 은 셋 다 등록증 그대로, `unsure` 는 읽지 못한 칸이 있어 모르는 것.
 */
export function comparedToPaper(
  fields: readonly BusinessField[],
  values: BusinessValues,
  reading: CertificateReading | null,
): { readonly how: "differs" | "same" | "unsure" | "record"; readonly fields: BusinessField[] } {
  const together = fields.filter((field) => differsHow(field) === "oneOfThree");
  const others = fields.filter((field) => differsHow(field) === "differs");
  if (together.length === 0 && others.length > 0) return { how: "record", fields: others };
  const three = (Object.keys(values) as BusinessField[]).filter(
    (field) => differsHow(field) === "oneOfThree",
  );
  const read = valuesOf(reading);
  const isRead = (field: BusinessField) =>
    !isUnsure(reading, field) &&
    (field === "representative_name"
      ? (reading?.representatives.length ?? 0) > 0 && !reading?.representatives_missing
      : read[field] !== "");
  if (!three.every(isRead)) return { how: "unsure", fields: [...three, ...others] };
  const wrong = three.filter((field) =>
    field === "representative_name"
      ? !reading?.representatives.some((name) => plain(name) === plain(values[field]))
      : plain(read[field]) !== plain(values[field]),
  );
  return wrong.length > 0
    ? { how: "differs", fields: [...wrong, ...others] }
    : { how: "same", fields: three };
}

/** 적은 값이 국세청 기록과 달랐어요: 고칠 칸만 보이고, 고치면 바로 다시 확인해요. */
export function Differs({
  values,
  setValues,
  reading,
  claim,
  again,
  onSend,
  onCertificate,
}: {
  readonly values: BusinessValues;
  readonly setValues: (values: BusinessValues) => void;
  readonly reading: CertificateReading | null;
  readonly claim: Claim;
  readonly again: ClaimCall;
  readonly onSend: () => void;
  readonly onCertificate: () => void;
}): React.ReactElement {
  const t = useTranslations("business.differs");
  const inquiry = useInquiryAddress();
  // 낸 값으로 한 번 정해요: 고치는 동안 칸이 바뀌지 않아요.
  const [sent] = useState(values);
  const [{ how, fields }] = useState(() =>
    comparedToPaper(differingFields(claim), values, reading),
  );
  const [only] = fields;
  const errors = useMemo(
    () =>
      how === "unsure"
        ? undefined
        : Object.fromEntries(
            fields.map((field) => [
              field,
              t(differsHow(field) === "differs" ? "record.mark" : "mark"),
            ]),
          ),
    [fields, how, t],
  );
  const retake = (
    <Button size="l" color="neutral" variant="weak" onPress={onCertificate}>
      {t(reading ? "retake" : "upload")}
    </Button>
  );
  const aside = {
    title: t(reading ? "paper" : "like"),
    children: (
      <CertificatePaper
        values={reading ? valuesOf(reading) : null}
        lit={how === "same" ? [] : fields}
      />
    ),
    narrow: reading ? ("above" as const) : ("none" as const),
  };
  if (how === "same") return <Same fields={fields} values={values} aside={aside} retake={retake} />;
  return (
    <StepPanel
      at={4}
      question={
        (how === "differs" && fields.length === 1 && wordOf(t, `one.${only}`)) ||
        t(how === "differs" ? "title" : `${how}.title`)
      }
      description={t(how === "differs" ? "what" : `${how}.what`)}
      asset={{ icon: "warning", color: "red" }}
      errors={errors}
      onSubmit={onSend}
      note={again.error && <NotSent of={again.error} />}
      aside={aside}
      footer={
        <>
          {how === "differs" ? null : retake}
          <Button block size="l" type="submit" loading={again.isPending}>
            {t("submit")}
          </Button>
        </>
      }
    >
      <Stack gap="16">
        {fields.map((field) => (
          <ValueField
            key={field}
            field={field}
            values={values}
            onChange={setValues}
            representatives={reading?.representatives ?? []}
            {...(how === "differs" && differsHow(field) === "oneOfThree" && { wrong: sent[field] })}
          />
        ))}
      </Stack>
      <List>
        {how === "differs" && (
          <ListRow icon="camera" title={t("again")} note={t("againNote")} onPress={onCertificate} />
        )}
        {inquiry && (
          <ListRow
            icon="chat"
            title={t("inquiry")}
            note={t("inquiryNote")}
            href={`mailto:${inquiry}`}
          />
        )}
      </List>
    </StepPanel>
  );
}

/** 셋 다 등록증 그대로인데 국세청 기록과 달라요: 고칠 칸이 없으니 저희가 확인해요. */
function Same({
  fields,
  values,
  aside,
  retake,
}: {
  readonly fields: readonly BusinessField[];
  readonly values: BusinessValues;
  readonly aside: React.ComponentProps<typeof StepPanel>["aside"];
  readonly retake: React.ReactNode;
}): React.ReactElement {
  const t = useTranslations("business.differs");
  const name = useTranslations("business.field");
  const inquiry = useInquiryAddress();
  return (
    <StepPanel
      at={4}
      question={t("same.title")}
      description={t(inquiry ? "same.what" : "same.noInquiry")}
      asset={{ icon: "warning", color: "red" }}
      aside={aside}
      footer={
        <>
          {retake}
          {inquiry && (
            <Button block size="l" onPress={() => window.location.assign(`mailto:${inquiry}`)}>
              {t("inquiry")}
            </Button>
          )}
        </>
      }
    >
      <List>
        {fields.map((field) => (
          <ListRow key={field} name={name(field)} title={shownValue(values, field)} />
        ))}
      </List>
    </StepPanel>
  );
}
