import { formatNumber, formatSourceDay } from "@perfectory/korean";

/** Labelled values on one line, each in the words `say` has for it; a value left out is not shown. */
export function labelled<Key extends string>(
  say: (key: Key, words: { value: string }) => string,
  fields: [Key, string | null | undefined][],
): string {
  return fields.flatMap(([key, value]) => (value ? [say(key, { value })] : [])).join(" · ");
}

/** A figure for `labelled`: null where nothing was entered, which the register writes as 0. */
export const figure = (value: number | null | undefined) => (value ? String(value) : null);

/** The same of square metres, as the rest of the screen writes a number. */
export const squareMetres = (value: number | null | undefined) =>
  value ? formatNumber(value, { maximumFractionDigits: 2 }) : null;

/** A day the source may leave out. */
export const day = (value: string | null | undefined) => value && formatSourceDay(value);
