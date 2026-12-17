/**
 * SP6-iv: 매물 등록/수정 zod schema.
 *
 * Server-side 도메인이 SSOT. 본 schema 는 form UX assist (즉각 피드백) — 통과해도
 * server 가 거부할 수 있음 (도메인 invariant 우선). 차이 발견 시 backend 가 진실.
 *
 * 값 목록, 길이 제한, 거래 유형별 금액 규칙(`V003_01`)은 `@gongzzang/api-types` 가
 * Rust `OpenAPI` 에서 생성해요.
 */

import {
  contactVisibilityValues,
  listingDescriptionSchema,
  listingTitleSchema,
  listingTypeValues,
  transactionTypeRequiredAmounts,
  transactionTypeValues,
} from "@gongzzang/api-types";
import { z } from "zod";

export const LISTING_TYPES = listingTypeValues;

export const TRANSACTION_TYPES = transactionTypeValues;

export const CONTACT_VISIBILITIES = contactVisibilityValues;

const PNU_REGEX = /^\d{19}$/;

// zod 4: errorMap → `error` callback, invalid_type_error 제거 (메시지는 fallback
// custom validator 또는 issue.message 처리). enum 메시지는 default 가 충분.
//
// i18n SSOT: message 는 *i18n key* (예: 'listingForm.errors.pnuFormat'). caller
// (form component) 가 `errors.[field].message` 표시 시 `useTranslations` 로
// translate. apps/web/lib/i18n/ko.json 의 listingForm.errors.* 와 동기화.
const baseListingFields = z.object({
  parcel_pnu: z.string().regex(PNU_REGEX, "listingForm.errors.pnuFormat"),
  listing_type: z.enum(LISTING_TYPES),
  transaction_type: z.enum(TRANSACTION_TYPES),
  price_krw: z.number().int().positive("listingForm.errors.priceMin"),
  deposit_krw: z.number().int().positive().nullable(),
  monthly_rent_krw: z.number().int().positive().nullable(),
  area_m2: z.number().positive("listingForm.errors.areaMin"),
  title: z
    .string()
    .min(listingTitleSchema.minLength, "listingForm.errors.titleRequired")
    .max(listingTitleSchema.maxLength, "listingForm.errors.titleMax"),
  description: z
    .string()
    .max(listingDescriptionSchema.maxLength, "listingForm.errors.descriptionMax"),
  // 폼 default 는 react-hook-form 의 defaultValues 가 셋팅 — schema 의 default
  // 는 input/output type 불일치 (zod 4) 로 react-hook-form Resolver 와 충돌.
  contact_visibility: z.enum(CONTACT_VISIBILITIES),
});

/**
 * Cross-field invariant — 거래 유형 별 deposit/monthly_rent 필요 여부. 규칙은 도메인
 * `TransactionType::requires_*` 가 정본이고 OpenAPI 로 받아요 (SSOT 33).
 */
function refineTransactionFields(
  data: z.infer<typeof baseListingFields>,
  ctx: z.RefinementCtx,
): void {
  const required = transactionTypeRequiredAmounts[data.transaction_type];
  for (const field of ["deposit_krw", "monthly_rent_krw"] as const) {
    if ((data[field] !== null) === required[field]) continue;
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: [field],
      message: required[field]
        ? "listingForm.errors.amountRequired"
        : "listingForm.errors.amountForbidden",
    });
  }
}

export const createListingSchema = baseListingFields.superRefine(refineTransactionFields);

export type CreateListingFormValues = z.infer<typeof createListingSchema>;

export const CreateListingResponseSchema = z.object({
  // shortcut: the old Gongzzang listing id, until root ADR-0658 slice 6 moves listing writes to the platform.
  id: z.string().regex(/^lst_[0-9A-HJKMNP-TV-Z]{26}$/),
  version: z.number().int().positive(),
});

export type CreateListingResponse = z.infer<typeof CreateListingResponseSchema>;
