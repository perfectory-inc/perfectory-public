/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPriceKrw } from "@perfectory/korean";
import { AmountField, Checkbox, MultilineTextField, RadioCards, Stack, Text } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { wordOf } from "@/lib/i18n/word-of";
import { lacksOf } from "@/lib/listings/answers";
import {
  type Answers,
  CATEGORIES,
  DEAL_AMOUNTS,
  DEAL_TYPES,
  ofCategory,
  ofDeal,
  ofScope,
  SCOPES,
  VISIBILITIES,
} from "@/lib/listings/schema";
import type { Change } from "./writing";

export type Asked = { readonly answers: Answers; readonly change: Change };

/** 이름 아래의 칸들. */
export const Named = ({
  name,
  children,
}: {
  readonly name: string;
  readonly children: ReactNode;
}): React.ReactElement => (
  <Stack gap="8">
    <Text typography="body-small" strong>
      {name}
    </Text>
    {children}
  </Stack>
);

/** 빠진 칸에 보일 말. */
export function useLacks(answers: Answers) {
  const t = useTranslations("sell.lacks");
  const lacks = lacksOf(answers);
  return (field: keyof typeof lacks) => {
    const lack = lacks[field];
    return lack ? { check: t(lack) } : {};
  };
}

const CATEGORY_ICONS = { factory: "factory", warehouse: "dock", land: "area" } as const;

export function KindStep({ answers, change }: Asked): React.ReactElement {
  const t = useTranslations("listings");
  const lack = useLacks(answers);
  return (
    <Stack gap="16">
      <Named name={t("filter.category")}>
        <RadioCards
          row
          label={t("filter.category")}
          value={answers.category ?? undefined}
          onChange={(category) => change((now) => ofCategory(now, category))}
          items={CATEGORIES.map((value) => ({
            value,
            label: t(`values.Category.${value}`),
            icon: CATEGORY_ICONS[value],
          }))}
          {...lack("category")}
        />
      </Named>
      <Named name={t("filter.deal_type")}>
        <RadioCards
          row
          label={t("filter.deal_type")}
          value={answers.deal_type ?? undefined}
          onChange={(deal) => change((now) => ofDeal(now, deal))}
          items={DEAL_TYPES.map((value) => ({ value, label: t(`values.DealType.${value}`) }))}
          {...lack("deal_type")}
        />
      </Named>
    </Stack>
  );
}

export function ScopeStep({ answers, change }: Asked): React.ReactElement {
  const t = useTranslations("sell");
  const { deal_type, scope } = answers;
  const deal = deal_type ?? "sale";
  return (
    <RadioCards
      label={t(`step.scope.${deal}`)}
      value={scope === "unsaid" || scope === null ? undefined : scope}
      onChange={(to) => change((now) => ofScope(now, to))}
      items={SCOPES[deal].map((value) => ({
        value,
        label: wordOf(t, `scope.${deal}.${value}`) ?? value,
        note: wordOf(t, `scope.${deal}.${value}Note`),
      }))}
      {...((scope === null || scope === "unsaid") && { check: t("lacks.scope") })}
    />
  );
}

export function PriceStep({ answers, change }: Asked): React.ReactElement {
  const t = useTranslations("sell");
  const words = useTranslations("listings.filter");
  const lack = useLacks(answers);
  return (
    <Stack gap="16">
      {DEAL_AMOUNTS[answers.deal_type ?? "sale"].map((field) => (
        <AmountField
          key={field}
          label={words(field)}
          value={answers[field] ?? undefined}
          say={formatPriceKrw}
          onChange={(to) => change({ [field]: to ?? null })}
          {...lack(field)}
        />
      ))}
      <Checkbox
        label={t("negotiable")}
        checked={answers.price_negotiable}
        onChange={(price_negotiable) => change({ price_negotiable })}
      />
    </Stack>
  );
}

export function TextStep({ answers, change }: Asked): React.ReactElement {
  const t = useTranslations("sell.text");
  return (
    <MultilineTextField
      label={t("label")}
      help={t("help")}
      value={answers.description}
      onChange={(description) => change({ description })}
    />
  );
}

export function OpenStep({ answers, change }: Asked): React.ReactElement {
  const t = useTranslations("sell.open");
  const words = useTranslations("listings.values.Visibility");
  return (
    <RadioCards
      label={t("label")}
      value={answers.visibility}
      onChange={(visibility) => change({ visibility })}
      items={VISIBILITIES.map((value) => ({ value, label: words(value), note: t(value) }))}
    />
  );
}
