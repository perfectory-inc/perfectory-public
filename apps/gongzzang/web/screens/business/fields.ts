import type { BusinessField } from "@/lib/data/business";

/** 등록증의 칸과 차례. 상한은 회원 서비스가 받는 길이예요. */
export const FIELDS = [
  { field: "registration_number", maxLength: 12, inputMode: "numeric" },
  { field: "trade_name", maxLength: 200 },
  { field: "representative_name", maxLength: 50 },
  { field: "opened_on" },
  { field: "address", maxLength: 300 },
  { field: "sector", maxLength: 100 },
  { field: "item", maxLength: 100 },
  { field: "corporate_registration_number", maxLength: 14, inputMode: "numeric" },
] as const satisfies readonly {
  field: BusinessField;
  maxLength?: number;
  inputMode?: "numeric";
}[];
