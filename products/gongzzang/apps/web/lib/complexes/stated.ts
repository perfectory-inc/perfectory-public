/**
 * A value the source actually stated. Blank-but-present text, or a lone dash, is not a statement.
 */
export function stated(value: string | null | undefined): string | undefined {
  if (value == null) return undefined;
  const trimmed = value.trim();
  return trimmed === "" || trimmed === "-" ? undefined : trimmed;
}
