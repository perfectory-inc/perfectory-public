/** `YYYYMMDD` as `YYYY.MM.DD`; anything else as it came (the provider's text). */
export function dayLabel(day: string): string {
  return /^\d{8}$/.test(day) ? `${day.slice(0, 4)}.${day.slice(4, 6)}.${day.slice(6)}` : day;
}

/** A figure the provider filled: the register writes 0 where nothing was entered, so 0 is not shown. */
export function filled(value: string | null | undefined): value is string {
  return !!value && Number(value) !== 0;
}

/** Labelled values on one line, each in the words `say` has for it; a value left out is not shown. */
export function labelled(
  say: (key: string, words: { value: string }) => string,
  fields: [string, string | null | undefined][],
): string {
  return fields.flatMap(([key, value]) => (value ? [say(key, { value })] : [])).join(" · ");
}

/** A figure for `labelled`: null where the provider filled nothing in. */
export const figure = (value: string | null | undefined) => (filled(value) ? value : null);

/** A `YYYYMMDD` for `labelled`. */
export const day = (value: string | null | undefined) => value && dayLabel(value);
