// apps/web/lib/complexes/wire-values.ts
//
// The Catalog wire values an industrial complex carries, and the one place that turns them into
// Korean.
//
// Both surfaces that show a complex — the list row and the `complex` panel's summary card — have to
// say `national` as 국가산업단지 and `site_completed` as 조성완료. Two copies of that mapping is a defect on
// its own terms (root AGENTS.md ★ 2): the copies drift, and nothing decides which one is right.
// So the labels live here and the message keys live under one i18n namespace, `complexValues`.
//
// A value outside the known set falls through to the source's own string rather than rendering a
// message-key path. Showing what the source said is honest; inventing a label for it is not.

// The value sets are the Foundation domain's, generated from the pinned Catalog OpenAPI document
// (`products/gongzzang/scripts/generate-catalog-values.ts`) — never listed here by hand.
import type { useTranslations } from "next-intl";
import { COMPLEX_KINDS, DEVELOPMENT_STAGES, LOT_SALES_STATUSES } from "./catalog-values.generated";

export { COMPLEX_KINDS, DEVELOPMENT_STAGES, LOT_SALES_STATUSES };

export type ComplexKind = (typeof COMPLEX_KINDS)[number];
export type DevelopmentStage = (typeof DEVELOPMENT_STAGES)[number];
export type LotSalesStatus = (typeof LOT_SALES_STATUSES)[number];

/** The i18n namespace holding one label per wire value above. */
export const COMPLEX_VALUES_NAMESPACE = "complexValues";

export function isComplexKind(value: string): value is ComplexKind {
  return (COMPLEX_KINDS as readonly string[]).includes(value);
}

export function isDevelopmentStage(value: string): value is DevelopmentStage {
  return (DEVELOPMENT_STAGES as readonly string[]).includes(value);
}

export function isLotSalesStatus(value: string): value is LotSalesStatus {
  return (LOT_SALES_STATUSES as readonly string[]).includes(value);
}

/**
 * A value the source actually stated. Blank-but-present text, or a lone dash, is not a statement.
 */
export function stated(value: string | null | undefined): string | undefined {
  if (value == null) return undefined;
  const trimmed = value.trim();
  return trimmed === "" || trimmed === "-" ? undefined : trimmed;
}

/** A translator scoped to {@link COMPLEX_VALUES_NAMESPACE}. */
type ValueTranslator = ReturnType<typeof useTranslations<typeof COMPLEX_VALUES_NAMESPACE>>;

export function complexKindLabel(
  t: ValueTranslator,
  raw: string | null | undefined,
): string | undefined {
  const value = stated(raw);
  if (value === undefined) return undefined;
  return isComplexKind(value) ? t(`kind.${value}`) : value;
}

export function developmentStageLabel(
  t: ValueTranslator,
  raw: string | null | undefined,
): string | undefined {
  const value = stated(raw);
  if (value === undefined) return undefined;
  return isDevelopmentStage(value) ? t(`developmentStage.${value}`) : value;
}

export function lotSalesStatusLabel(
  t: ValueTranslator,
  raw: string | null | undefined,
): string | undefined {
  const value = stated(raw);
  if (value === undefined) return undefined;
  return isLotSalesStatus(value) ? t(`lotSales.${value}`) : value;
}
