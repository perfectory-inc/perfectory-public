import { useTranslations } from "next-intl";
import { useAsides } from "@/lib/aside";
import type { Listing } from "@/lib/listings/platform";
import { isPart, isUnit, type Space } from "@/lib/listings/schema";
import { type UnitWords, useUnitWords } from "@/lib/listings/units";
import { linesOf, unitGroups } from "@/lib/listings/where";
import { nameOf } from "@/lib/parcels/parcel";
import { useRegisters } from "@/lib/parcels/use-parcel";

/** A unit, a whole floor of them, or a part of a building that a listing offers, in words. */
export interface Offered extends UnitWords {
  readonly spaces: readonly Space[];
}

/** What the parcel a space of a listing is on is asked for by. */
export const parcelOf = (parcels: Listing["parcels"], { pnu }: Pick<Space, "pnu">): string =>
  nameOf(parcels.find((lot) => lot.pnu === pnu) ?? { pnu });

/**
 * Says what some of `spaces` offer short of whole buildings: each part of a building, each unit, and as one a floor
 * all of whose units are offered.
 */
export function useOfferedParts({
  parcels,
  spaces,
}: Pick<Listing, "parcels" | "spaces">): (of: readonly Space[]) => readonly Offered[] {
  const words = useUnitWords();
  const named = spaces.find(isUnit);
  const [register] = useAsides(useRegisters(named ? [parcelOf(parcels, named)] : []), "register");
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

/**
 * What a listing offers short of all of it, as its badges: "호실 · 7층", "2층 전부(12호)", "건물만 · 땅 제외". `named` says
 * which unit it is, for its owner to tell one of theirs from another: "701호 · 7층", "701호 외 2곳".
 */
export function useOfferedBadges(listing: Listing, named = false): string[] {
  const { scope, spaces } = listing;
  const t = useTranslations("listings.offered");
  const offered = useOfferedParts(listing)(spaces);
  if (scope === "building_only") return [t("buildingOnly")];
  const [part, ...others] = offered;
  if (!part) return scope === "part" ? [t("part")] : [];
  if (named) {
    return others.length > 0
      ? [t("andOthers", { name: part.name, count: others.length })]
      : [part.name, part.floor].filter((word) => word !== null);
  }
  const units = offered.flatMap((one) => one.spaces).filter(isUnit).length;
  if (units === 0)
    return [[t("part"), others.length === 0 && part.floor].filter(Boolean).join(" · ")];
  if (others.length > 0) return [t("units", { count: units })];
  return [units > 1 ? part.name : [t("unnamed"), part.floor].filter(Boolean).join(" · ")];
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
