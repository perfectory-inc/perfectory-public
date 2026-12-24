import { useTranslations } from "next-intl";
import type { BuildingUnit } from "@/lib/api/building-units";
import type { Building, BuildingsResponse } from "@/lib/api/buildings";
import { compareHoName, unitFloorRank, unitFloorText } from "@/lib/api/unit-floor";
import type { Asset } from "@/lib/listings/asset-fields";
import { formatArea } from "@/lib/listings/format";

/** A floor of a building offered in part, in the building document's words. */
export type OfferedFloor = NonNullable<NonNullable<Asset["part"]>["floors"]>[number];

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
  /** "7층", when the register or the seller says it. */
  floor: string | null;
  area_m2: number | null;
  /** Its floor and area, as they are said beside the name. */
  facts: string[];
}

/** A unit as the register names it, or a part of a building as its seller wrote it. */
export function useUnitWords(): {
  unit: (unit: BuildingUnit) => UnitWords;
  part: (part: NonNullable<Asset["part"]>) => UnitWords;
} {
  const t = useTranslations("listings.offered");
  const tFloor = useTranslations("panels.parcel.floors");
  const words = (name: string, floor: string | null, area_m2: number | null): UnitWords => ({
    name,
    floor,
    area_m2,
    facts: [floor, area_m2 === null ? null : formatArea(area_m2)].filter((fact) => fact !== null),
  });
  // A name is its number alone ("711") or already said in full ("711호", "상가").
  const named = (ho: string) => (/\d$/.test(ho) ? t("ho", { ho }) : ho);
  return {
    unit: (unit) => {
      const floor = unitFloorText(unit, tFloor);
      const ho = unit.ho_name.trim();
      const name = [unit.dong_name.trim(), ho ? named(ho) : t("unnamed")].filter(Boolean).join(" ");
      return words(name, floor, unit.exclusive_area_m2);
    },
    part: ({ unit_name, floors, area_m2 }) => {
      const said = floors?.map((floor) => unitFloorText(floor, tFloor)).join(", ") || null;
      return words(unit_name ? named(unit_name) : t("part"), said, area_m2 ?? null);
    },
  };
}
