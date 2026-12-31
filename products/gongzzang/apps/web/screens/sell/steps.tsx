/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPriceKrw } from "@perfectory/korean";
import { AmountField, Checkbox, MultilineTextField, RadioCards, Stack } from "@perfectory/ui";
import sellWords from "@/lib/i18n/messages/sell.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { lacksOf } from "@/lib/listings/answers";
import { withOption } from "@/lib/listings/facilities";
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
import { type Terms, termsAsked } from "@/lib/listings/terms";
import { listingWords } from "@/lib/listings/words";
import { Named } from "./named";
import type { Change } from "./writing";

const useTranslations = translationsFrom(listingWords, sellWords);

export type Asked = { readonly answers: Answers; readonly change: Change };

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
      <Named name={t("fields.category")}>
        <RadioCards
          row
          label={t("fields.category")}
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
      <Named name={t("fields.deal_type")}>
        <RadioCards
          row
          label={t("fields.deal_type")}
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
  const words = useTranslations("listings.fields");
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
      {termsAsked(answers).fee && (
        <AmountField
          label={t("terms.fee")}
          value={answers.terms.management_fee_krw}
          say={formatPriceKrw}
          onChange={(fee) =>
            change((now) => ({
              ...now,
              terms: withOption(now.terms, "management_fee_krw", fee ?? null) as Terms,
            }))
          }
        />
      )}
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
