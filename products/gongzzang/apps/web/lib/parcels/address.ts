import { queryOptions } from "@tanstack/react-query";
import type { components } from "@/lib/api/foundation-data.generated";
import { readData } from "@/lib/search/data-api";
import type { Parcel } from "./parcel";

/** A parcel's address by its lot number, as its own answer says it. */
export const addressOf = ({ address: { region, lot } }: Pick<Parcel, "address">): string =>
  region ? `${region} ${lot}` : lot;

/**
 * The lot number a PNU spells: its 11th digit is the 대장 구분 (2 is 임야대장, written 산), then
 * four digits of 본번 and four of 부번, a 부번 of 0 left out. The same rule as dawneer's
 * `consoles/dawneer/web/src/lib/labels.ts`.
 */
export function jibunOf(pnu: string, mountain: string): string {
  const main = Number(pnu.slice(11, 15));
  const sub = Number(pnu.slice(15, 19));
  const lot = sub === 0 ? `${main}` : `${main}-${sub}`;
  return pnu[10] === "2" ? `${mountain} ${lot}` : lot;
}

/** The address of a parcel whose own answer is not at hand: its legal dong's name, when read, and the lot. */
export function parcelAddress(pnu: string, dong: string | undefined, mountain: string): string {
  const jibun = jibunOf(pnu, mountain);
  return dong ? `${dong} ${jibun}` : jibun;
}

/**
 * The legal dong `pnu` is in as it is today, by its name from its 시·도 down and its middle: the region registry's, which
 * knows a renumbered region too. Null when no region has the number.
 */
export const dongQuery = (pnu: string) => {
  const code = pnu.slice(0, 10);
  return queryOptions({
    queryKey: ["region", code],
    queryFn: async ({ signal }) => {
      const { found } = await readData<components["schemas"]["RegionLookupResponse"]>(
        `regions:lookup?codes=${code}`,
        signal,
      );
      return found[0]?.region ?? null;
    },
    staleTime: 60 * 60_000,
  });
};
