/**
 * `YYYYMMDD` or `YYYY-MM-DD` as `YYYY.MM.DD`, and the month `YYYY-MM` as `YYYY.MM`; anything else as it came (the
 * provider's text).
 */
export function dayLabel(day: string): string {
  return day
    .replace(/^(\d{4})-?(\d{2})-?(\d{2})$/, "$1.$2.$3")
    .replace(/^(\d{4})-(\d{2})$/, "$1.$2");
}

/** A figure the provider filled: the register writes 0 where nothing was entered, so 0 is not shown. */
export function filled(value: string | null | undefined): value is string {
  return !!value && Number(value) !== 0;
}

/** Labelled values on one line, each in the words `say` has for it; a value left out is not shown. */
export function labelled<Key extends string>(
  say: (key: Key, words: { value: string }) => string,
  fields: [Key, string | null | undefined][],
): string {
  return fields.flatMap(([key, value]) => (value ? [say(key, { value })] : [])).join(" · ");
}

/** A figure for `labelled`: null where the provider filled nothing in. */
export const figure = (value: string | null | undefined) => (filled(value) ? value : null);

/** The same of square metres, as the rest of the screen writes a number. */
export const squareMetres = (value: string | null | undefined) =>
  filled(value) ? Number(value).toLocaleString("ko-KR", { maximumFractionDigits: 2 }) : null;

/** `dayLabel` of a day the source may leave out. */
export const day = (value: string | null | undefined) => value && dayLabel(value);
