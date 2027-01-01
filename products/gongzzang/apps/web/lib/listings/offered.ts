import { useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { parcelBuildingsQuery } from "@/features/parcel";
import { useAside } from "@/lib/aside";
import type { Listing, ListingCard } from "@/lib/listings/platform";
import { isPart, isUnit, type Space } from "@/lib/listings/schema";
import { type UnitWords, useUnitWords } from "@/lib/listings/units";
import { linesOf, unitGroups } from "@/lib/listings/where";

/** A unit, a whole floor of them, or a part of a building that a listing offers, in words. */
export interface Offered extends UnitWords {
  readonly spaces: readonly Space[];
}

/**
 * Says what some of `spaces` offer short of whole buildings: each part of a building, each unit, and as one a floor
 * all of whose units are offered.
 */
export function useOfferedParts(
  spaces: readonly Space[],
): (of: readonly Space[]) => readonly Offered[] {
  const words = useUnitWords();
  const named = spaces.find(isUnit);
  const register = useAside(useRead(named ? parcelBuildingsQuery(named.pnu) : null), "register");
  const lines = register ? linesOf(register, words.floorText) : [];
  return (of) => {
    const units = of.filter(isUnit);
    const groups = unitGroups(lines, new Set(units.flatMap(({ unit_id }) => unit_id ?? [])));
    const known = groups.map((group) => ({
      spaces: units.filter(({ unit_id }) => group.units.some(({ id }) => id === unit_id)),
      ...words.group(group),
    }));
    const unread = words.group({ whole: null, units: [] });
    return [
      ...known,
      ...units
        .filter((unit) => !known.some(({ spaces: said }) => said.includes(unit)))
        .map((unit) => ({ spaces: [unit], ...unread })),
      ...of.filter(isPart).map((space) => ({ spaces: [space], ...words.part(space) })),
    ];
  };
}

/** What a listing offers short of all of it, as its badges: "호실 · 7층", "2층 전부(12호)", "건물만 · 땅 제외". */
export function useOfferedBadges({ scope, spaces }: Listing): string[] {
  const t = useTranslations("listings.offered");
  const offered = useOfferedParts(spaces)(spaces);
  if (scope === "building_only") return [t("buildingOnly")];
  const [part, ...others] = offered;
  if (!part) return scope === "part" ? [t("part")] : [];
  const units = offered.flatMap((one) => one.spaces).filter(isUnit).length;
  if (units === 0)
    return [[t("part"), others.length === 0 && part.floor].filter(Boolean).join(" · ")];
  if (others.length > 0) return [t("units", { count: units })];
  return [units > 1 ? part.name : [t("unnamed"), part.floor].filter(Boolean).join(" · ")];
}

/**
 * Which of a building's units or parts a listing's row offers, to tell one from another: "701호 · 7층", "701호 외 2곳",
 * "건물만 · 땅 제외". Said of what the row has, so a list reads no building's document for it.
 */
export function useWhichOffered(): (card: ListingCard) => string[] {
  const t = useTranslations("listings.offered");
  const { named } = useUnitWords();
  return ({ listing: { scope }, offered, building }) => {
    if (scope === "building_only") return [t("buildingOnly")];
    if (!offered || offered.kind === "building") return scope === "part" ? [t("part")] : [];
    const { kind, count, name: called } = offered;
    const name = called ? named(called) : t(kind === "unit" ? "unnamed" : "part");
    if (count > 1) return [t("andOthers", { name, count: count - 1 })];
    return [name, building.floor].filter((word) => word !== null);
  };
}

/** Whether the land goes with the buildings, in the detail's words: also that its seller never said. */
export function useLandWords(): (listing: Listing) => string | null {
  const t = useTranslations("listings.offered");
  return ({ category, deal_type, scope, spaces }) => {
    if (category === "land" || scope === "part") return null;
    if (scope === "building_only") return t("buildingOnly");
    if (deal_type === "lease") return scope ? t("allOfBuilding") : null;
    if (scope) return t("landToo");
    return spaces.some((space) => !isUnit(space)) ? t("landUnsaid") : null;
  };
}
