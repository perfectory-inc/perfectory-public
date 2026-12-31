/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, List, ListRow, Stack } from "@perfectory/ui";
import { useState } from "react";
import { type BusinessField, type BusinessValues, isUnsure, lacks } from "@/lib/data/business";
import businessWords from "@/lib/i18n/messages/business.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { CertificatePaper, shownValue } from "./certificate-paper";
import type { Certificate } from "./certificate-step";
import { FIELDS } from "./fields";
import { StepPanel } from "./step-panel";
import { ValueField } from "./value-field";

const useTranslations = translationsFrom(businessWords);

/**
 * 등록증에서 읽은 값을 확인해요. 잘 읽힌 칸은 줄로 보이고 누르면 고쳐요. 꼭 있어야 하는데 못 읽은 칸은 처음부터 열려
 * 있어요. 읽은 것이 없으면 모든 칸을 직접 적어요.
 */
export function ValuesStep({
  values,
  setValues,
  certificate: { reading },
  onBack,
  onNext,
}: {
  readonly values: BusinessValues;
  readonly setValues: (values: BusinessValues) => void;
  readonly certificate: Certificate;
  readonly onBack: () => void;
  readonly onNext: () => void;
}): React.ReactElement {
  const t = useTranslations("business.values");
  const name = useTranslations("business.field");
  // 한 번 정해요: 적는 동안 칸이 닫히지 않아요.
  const [open, setOpen] = useState<readonly BusinessField[]>(() =>
    FIELDS.map(({ field }) => field).filter(
      (field) =>
        !reading ||
        lacks(values, field) ||
        (field === "representative_name" && reading.representatives_missing),
    ),
  );
  const [checked, setChecked] = useState<readonly BusinessField[]>([]);
  const unsure = FIELDS.map(({ field }) => field).filter(
    (field) => isUnsure(reading, field) && !checked.includes(field),
  );
  // 적은 번호가 법인의 것이면 법인등록번호도 물어요.
  const write = (next: BusinessValues) => {
    setValues(next);
    const asked = FIELDS.map(({ field }) => field).filter(
      (field) => lacks(next, field) && !open.includes(field),
    );
    if (asked.length > 0) setOpen([...open, ...asked]);
  };
  const close = (field: BusinessField) => {
    setOpen(open.filter((each) => each !== field));
    setChecked([...checked, field]);
  };
  const rows = FIELDS.filter(({ field }) => !open.includes(field));
  const fields = FIELDS.filter(({ field }) => open.includes(field));
  return (
    <StepPanel
      at={3}
      question={t(reading ? "title" : "writeTitle")}
      description={t(reading ? "what" : "writeWhat")}
      onSubmit={onNext}
      footer={
        <>
          <Button size="l" color="neutral" variant="weak" onPress={onBack}>
            {t("back")}
          </Button>
          <Button block size="l" type="submit">
            {t(reading ? "same" : "next")}
          </Button>
        </>
      }
      aside={{
        title: t(reading ? "paper" : "like"),
        children: <CertificatePaper values={reading ? values : null} lit={[...unsure, ...open]} />,
        narrow: reading ? (unsure.length > 0 ? "above-open" : "above") : "none",
      }}
    >
      {reading?.representatives_missing && (
        <Alert color="yellow" icon="warning">
          {t("representativesMissing")}
        </Alert>
      )}
      {rows.length > 0 && (
        <List>
          {rows.map(({ field }) => (
            <ListRow
              key={field}
              name={name(field)}
              title={shownValue(values, field) || t("none")}
              empty={!values[field]}
              onPress={() => setOpen([...open, field])}
              {...(unsure.includes(field) && {
                mark: { label: t("unsure"), color: "yellow" as const },
              })}
            />
          ))}
        </List>
      )}
      {fields.length > 0 && (
        <Stack gap="16">
          {fields.map(({ field }) => (
            <ValueField
              key={field}
              field={field}
              values={values}
              onChange={write}
              representatives={reading?.representatives ?? []}
              {...(field === "representative_name" && { help: t("representative") })}
              {...(reading &&
                !lacks(values, field) && {
                  action: <Button onPress={() => close(field)}>{t("done")}</Button>,
                })}
            />
          ))}
        </Stack>
      )}
    </StepPanel>
  );
}
