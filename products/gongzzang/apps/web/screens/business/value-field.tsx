/** @jsxImportSource @perfectory/ui */
"use client";

import { DatePicker, RadioCards, Stack, Text, TextField } from "@perfectory/ui";
import { type BusinessField, type BusinessValues, lacks } from "@/lib/data/business";
import businessWords from "@/lib/i18n/messages/business.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { FIELDS } from "./fields";

const useTranslations = translationsFrom(businessWords);

/** 등록증의 칸 하나를 적는 자리. 개업일은 달력이고, 대표가 여럿이면 그 가운데 골라요. */
export function ValueField({
  field,
  values,
  onChange,
  representatives = [],
  help,
  wrong,
  action,
}: {
  readonly field: BusinessField;
  readonly values: BusinessValues;
  readonly onChange: (values: BusinessValues) => void;
  /** 등록증에서 읽은 대표들. */
  readonly representatives?: readonly string[];
  readonly help?: string | undefined;
  /** 받지 않은 값: 그대로면 다시 보내지 않아요. */
  readonly wrong?: string | undefined;
  readonly action?: React.ReactNode;
}): React.ReactElement {
  const t = useTranslations("business");
  const label = t(`field.${field}`);
  const set = (value: string | undefined) => onChange({ ...values, [field]: value ?? "" });
  const missing = lacks(values, field)
    ? {
        check: t(
          field === "corporate_registration_number" ? "values.corporateNumber" : "values.asWritten",
        ),
      }
    : values[field] === wrong && { check: t("differs.fix") };
  if (field === "opened_on") {
    return (
      <Stack gap="4">
        <DatePicker
          size="m"
          name={field}
          label={label}
          value={values.opened_on || undefined}
          onChange={set}
          {...missing}
        />
        {help && (
          <Text typography="caption" color="tertiary">
            {help}
          </Text>
        )}
        {action}
      </Stack>
    );
  }
  if (field === "representative_name" && representatives.length > 1) {
    return (
      <RadioCards
        label={t("values.whichRepresentative")}
        value={values.representative_name || undefined}
        onChange={set}
        items={representatives.map((name) => ({ value: name, label: name }))}
        {...(missing && { check: t("values.whichRepresentative") })}
      />
    );
  }
  const { field: _, ...input } = FIELDS.find((each) => each.field === field) ?? FIELDS[1];
  return (
    <TextField
      size="l"
      name={field}
      label={label}
      value={values[field]}
      onChange={set}
      {...input}
      {...(help && { help })}
      {...(action !== undefined && { action })}
      {...missing}
    />
  );
}
