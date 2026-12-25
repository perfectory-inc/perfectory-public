// Korean words for the Catalog API's codes and numbers. The codes are the contract; these are
// only how the screen says them.

// The source's own words (`lrstt_ty`), one to one.
export const COMPLEX_KIND_LABEL: Record<string, string> = {
  national: "국가",
  general: "일반",
  urban_high_tech: "도시첨단",
  agricultural: "농공",
};

// The development stage codes with the source word each one names. Shown only for
// rows loaded before the platform carried the word itself (`status_raw`).
export const DEVELOPMENT_STAGE_LABEL: Record<string, string> = {
  site_completed: "조성완료",
  site_in_progress: "조성중",
  preparing: "준비중",
  compensating: "보상중",
};

// The source's own words (`lttot_sttus_nm`), one to one.
export const LOT_SALES_LABEL: Record<string, string> = {
  planned: "분양계획",
  in_progress: "분양중",
  completed: "분양완료",
};

/**
 * The word to show for a coded value: the source's own word when the platform carries it
 * (`*_raw`), otherwise this screen's table, otherwise the code itself. The
 * tables are a fallback for rows loaded before the words were kept, not a second source of truth.
 */
export function sourceWord(raw: string | null | undefined, table: Record<string, string>, code: string | null | undefined): string {
  if (raw != null && raw.trim() !== "") return raw;
  return label(table, code);
}

/** A code's Korean word, or the code itself when the screen does not know it yet. */
export function label(table: Record<string, string>, code: string | null | undefined): string {
  if (code == null) return "—";
  return table[code] ?? code;
}
