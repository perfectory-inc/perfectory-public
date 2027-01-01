/** 땅 하나의 답(`/v1/parcels/{이름}`)과 그 호실을, 시험이 적은 것만으로 지어내요. */

import type { Edition, Parcel, Section, SectionOf, Unit } from "@/lib/parcels/parcel";
import { filledOf, partsOf } from "./documents";

/** Repository-reserved synthetic number (99999 range, public-repository-safety). */
export const PNU = "9999900000100120003";
/** 땅의 장소 번호. 시험에서는 그 지번에서 지어요. */
export const placeOf = (pnu: string) => `00000000-0000-5000-8000-${pnu.slice(7)}`;
export const PLACE = placeOf(PNU);

/** 시험이 말하려는 칸만 적어요. */
export type Some<T> = T extends readonly (infer One)[]
  ? readonly Some<One>[]
  : T extends object
    ? { readonly [Key in keyof T]?: Some<T[Key]> | undefined }
    : T;
export type Said = {
  readonly [Name in Section]?: Some<SectionOf<Name>> | "not_yet" | "withheld" | undefined;
};

const SECTIONS = partsOf("Parcel", "sections");

/** 땅 하나. 적지 않은 갈래는 아무것도 없다고 답한 것이에요. */
export function parcel(
  said: Said = {},
  of: Partial<Omit<Parcel, "sections" | "address">> & {
    readonly address?: Some<Parcel["address"]>;
  } = {},
): Parcel {
  const { pnu = PNU } = of;
  const sections = SECTIONS.map((name) => {
    const value = said[name as Section];
    if (value === undefined) return [name, { state: "none" }];
    return [name, typeof value === "string" ? { state: value } : { state: "given", value }];
  });
  return filledOf("Parcel", {
    place_id: placeOf(pnu),
    pnu,
    status: "standing",
    legal_dong_code: pnu.slice(0, 10),
    as_of_region: pnu.slice(0, 2),
    numbers: [{ pnu }],
    ...of,
    address: { lot: "12-3", ...of.address },
    sections: Object.fromEntries(sections),
  }) as Parcel;
}

/** 한 땅의 호실들. */
export const unitsOf = (units: readonly Some<Unit>[]): readonly Unit[] =>
  (filledOf("UnitsSection", { state: "given", value: units }) as { value: readonly Unit[] }).value;

/** 갈래마다 그 원천이 `day` 의 것이라고 말하는 판. */
export const editionOf = (days: Partial<Record<Section, string>>, region = "99"): Edition =>
  ({
    sections: Object.fromEntries(
      Object.entries(days).map(([name, day]) => [
        name,
        { sources: [{ name: "synthetic", as_of: { [region]: day } }] },
      ]),
    ),
  }) as unknown as Edition;
