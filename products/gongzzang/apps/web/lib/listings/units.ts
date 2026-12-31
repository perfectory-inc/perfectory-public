import { formatArea } from "@perfectory/korean";
import type { BuildingUnit } from "@/lib/api/building-units";
import type { Building, BuildingsResponse } from "@/lib/api/buildings";
import { compareHoName, unitFloorRank, unitFloorText } from "@/lib/api/unit-floor";
import panelsWords from "@/lib/i18n/messages/panels.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import type { Space } from "@/lib/listings/platform";
import type { FloorText, UnitGroup } from "@/lib/listings/where";
import { listingWords } from "@/lib/listings/words";

const useTranslations = translationsFrom(listingWords, panelsWords);

/** A floor of a building offered in part, in the building document's words. */
export type OfferedFloor = NonNullable<Space["floors"]>[number];

const OFFERED_KINDS = [
  "above_ground",
  "basement",
  "rooftop",
] as const satisfies readonly OfferedFloor["floor_kind"][];

export const sameFloor = (a: OfferedFloor, b: OfferedFloor) =>
  a.floor_kind === b.floor_kind && a.floor_number === b.floor_number;

/** A building's floors from the bottom up, each once. */
export function floorsOf(building: Pick<Building, "floors"> | undefined): OfferedFloor[] {
  return (building?.floors ?? [])
    .flatMap((floor): OfferedFloor[] => {
      const floor_kind = OFFERED_KINDS.find((kind) => kind === floor.floor_kind);
      const { floor_number } = floor;
      return floor_kind && floor_number !== null ? [{ floor_kind, floor_number }] : [];
    })
    .filter((floor, at, all) => all.findIndex((other) => sameFloor(floor, other)) === at)
    .sort((a, b) => unitFloorRank(a) - unitFloorRank(b));
}

/** The units the register divides a parcel's buildings into, by building, floor and number. */
export function unitsOf(profile: BuildingsResponse): BuildingUnit[] {
  return [...profile.buildings.flatMap(({ units }) => units), ...profile.unlinked_units].sort(
    (a, b) =>
      a.dong_name.localeCompare(b.dong_name, "ko", { numeric: true }) ||
      unitFloorRank(a) - unitFloorRank(b) ||
      compareHoName(a, b),
  );
}

export interface UnitWords {
  /** "711호", with its building's name before it when it has one. */
  name: string;
  /** "711호" alone. */
  ho: string;
  /** "7층", when the register or the seller says it. */
  floor: string | null;
  /** Its area as it is said. */
  area: string | null;
  /** Its floor and area, as they are said beside the name. */
  facts: string[];
}

/** A unit as the register names it, or a part of a building as its seller wrote it. */
export function useUnitWords(): {
  unit: (unit: BuildingUnit) => UnitWords;
  part: (part: Space) => UnitWords;
  floorText: FloorText;
  /** One unit, or all of a floor's: "2층 전부(12호)", its units' area together. */
  group: (group: UnitGroup) => UnitWords;
} {
  const t = useTranslations("listings.offered");
  const tFloor = useTranslations("panels.parcel.floors");
  const words = (
    ho: string,
    floor: string | null,
    area_m2: number | null,
    dong = "",
  ): UnitWords => {
    const area = area_m2 === null ? null : formatArea(area_m2);
    const name = [dong, ho].filter(Boolean).join(" ");
    return { name, ho, floor, area, facts: [floor, area].filter((fact) => fact !== null) };
  };
  // A name is its number alone ("711") or already said in full ("711호", "상가").
  const named = (ho: string) => (/\d$/.test(ho) ? t("ho", { ho }) : ho);
  const unit = (of: BuildingUnit) => {
    const floor = unitFloorText(of, tFloor);
    const ho = of.ho_name.trim();
    const dong = of.dong_name.trim();
    const said = words(ho ? named(ho) : t("unnamed"), floor, of.exclusive_area_m2, dong);
    // One without a number is the whole of what the register calls its building: "경비실1".
    return ho || !dong ? said : { ...said, name: dong };
  };
  return {
    unit,
    group: ({ whole, units }) => {
      const [first] = units;
      if (!whole || !first) return first ? unit(first) : words(t("unnamed"), null, null);
      const areas = units.map(({ exclusive_area_m2 }) => exclusive_area_m2);
      const sum = areas.reduce((all, one) => (all === null || one === null ? null : all + one), 0);
      const name = t("wholeFloor", { floor: whole, count: units.length });
      const said = words(name, null, sum, first.dong_name.trim());
      return { ...said, facts: said.area ? [t("sum", { area: said.area })] : [] };
    },
    floorText: (floor) => unitFloorText(floor, tFloor),
    part: ({ name, floors, area_m2 }) => {
      const said = floors?.map((floor) => unitFloorText(floor, tFloor)).join(", ") || null;
      return words(name ? named(name) : t("part"), said, area_m2 ?? null);
    },
  };
}
