// The industrial complexes, from the two documents the platform publishes for everyone: the list, and one of each.
import { ask } from "@perfectory/platform/browser";
import type { ComplexIndex, ComplexProfile as Published } from "@perfectory/platform/documents";
import { queryOptions } from "@tanstack/react-query";

export type Complex = ComplexIndex["complexes"][number];

const published = async <Document>(path: string, signal: AbortSignal): Promise<Document> =>
  (await ask(`/v1/industrial-complexes/${path}`, { signal })).json() as Promise<Document>;

/** Every complex. It changes with a designation. */
export const complexesOptions = () =>
  queryOptions({
    queryKey: ["complexes"],
    queryFn: async ({ signal }) => (await published<ComplexIndex>("index/current.json", signal)).complexes,
    staleTime: 300_000,
  });

/** One complex's document, whose key its line of the list names and which never changes under it. */
export const complexProfileOptions = (key: string) =>
  queryOptions({
    queryKey: ["complex", key],
    queryFn: async ({ signal }) => (await published<Published>(key.replace(/^serving\/industrial_complex\//, ""), signal)).attributes,
    staleTime: Number.POSITIVE_INFINITY,
  });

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
const area = ({ official_area_sqm }: Complex) => Number(official_area_sqm ?? Number.NaN);
const byCode = (a: Complex, b: Complex) => (a.official_complex_code < b.official_complex_code ? -1 : 1);
const ORDER = {
  name: (a: Complex, b: Complex) => korean.compare(a.name, b.name),
  // One without an area comes last.
  area: (a: Complex, b: Complex) => (area(b) || 0) - (area(a) || 0),
  code: byCode,
};

/** The complexes a filter finds, in its order. */
export function complexesFound(all: readonly Complex[], { q = "", sidoCode, status, sort = "name" }: ComplexFilter): Complex[] {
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
export function sidosOf(all: readonly Complex[]): { value: string; label: string }[] {
  const names = new Map<string, string>();
  for (const { sido_code: code, sido_name: name } of all) if (code) names.set(code, name ?? names.get(code) ?? code);
  return [...names].sort(([a], [b]) => (a < b ? -1 : 1)).map(([value, label]) => ({ value, label }));
}

/** The words the source says of the sites, each once. */
export function statusesOf(all: readonly Complex[]): { value: string; label: string }[] {
  const words = new Set(all.flatMap(({ status_raw: word }) => word ?? []));
  return [...words].sort(korean.compare).map((word) => ({ value: word, label: word }));
}
