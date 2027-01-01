// What a list of the industrial complexes is found, ordered and picked by.
import type { ComplexLine } from "@perfectory/platform/data";

export interface ComplexFilter {
  /** Part of a name or of an official number. */
  q?: string;
  sidoCode?: string | undefined;
  /** How far the site is made, in the words of the source. */
  status?: string | undefined;
  /** By name when unsaid. */
  sort?: keyof typeof ORDER | undefined;
}

const korean = new Intl.Collator("ko");
const area = ({ official_area_sqm }: ComplexLine) => Number(official_area_sqm ?? Number.NaN);
const byCode = (a: ComplexLine, b: ComplexLine) => (a.official_complex_code < b.official_complex_code ? -1 : 1);
const ORDER = {
  name: (a: ComplexLine, b: ComplexLine) => korean.compare(a.name, b.name),
  // One without an area comes last.
  area: (a: ComplexLine, b: ComplexLine) => (area(b) || 0) - (area(a) || 0),
  code: byCode,
};

/** The complexes a filter finds, in its order. */
export function complexesFound(all: readonly ComplexLine[], { q = "", sidoCode, status, sort = "name" }: ComplexFilter): ComplexLine[] {
  const words = q.trim().toLowerCase();
  return all
    .filter(
      (one) =>
        (one.name.toLowerCase().includes(words) || one.official_complex_code.toLowerCase().includes(words)) &&
        (!sidoCode || one.sido_code === sidoCode) &&
        (!status || one.status_raw === status),
    )
    .sort((a, b) => ORDER[sort](a, b) || byCode(a, b));
}

/** The 시도 the complexes are in, by code. */
export function sidosOf(all: readonly ComplexLine[]): { value: string; label: string }[] {
  const names = new Map<string, string>();
  for (const { sido_code: code, sido_name: name } of all) if (code) names.set(code, name ?? names.get(code) ?? code);
  return [...names].sort(([a], [b]) => (a < b ? -1 : 1)).map(([value, label]) => ({ value, label }));
}

/** The words the source says of the sites, each once. */
export function statusesOf(all: readonly ComplexLine[]): { value: string; label: string }[] {
  const words = new Set(all.flatMap(({ status_raw: word }) => word ?? []));
  return [...words].sort(korean.compare).map((word) => ({ value: word, label: word }));
}
