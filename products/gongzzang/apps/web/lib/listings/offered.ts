import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { parcelBuildingsQuery } from "@/components/panels/parcel/queries";
import type { Asset } from "@/lib/listings/asset-fields";
import type { Listing } from "@/lib/listings/platform";
import { isBuilding, isUnit, scopeOf } from "@/lib/listings/schema";
import { type UnitWords, useUnitWords } from "@/lib/listings/units";
import { linesOf, unitGroups } from "@/lib/listings/where";

/** A unit, a whole floor of them, or a part of a building that a listing offers, in words. */
export interface Offered extends UnitWords {
  readonly assets: readonly Asset[];
}

/**
 * Says what some of `assets` offer short of whole buildings: each part of a building, each unit, and as one a floor
 * all of whose units are offered.
 */
export function useOfferedParts(
  assets: readonly Asset[],
): (of: readonly Asset[]) => readonly Offered[] {
  const words = useUnitWords();
  const named = assets.find(({ unit_id, pnu }) => unit_id && pnu);
  const register = useQuery({
    ...parcelBuildingsQuery(named?.pnu ?? ""),
    enabled: named !== undefined,
  }).data;
  const lines = register ? linesOf(register, words.floorText) : [];
  return (of) => {
    const units = of.filter(isUnit);
    const groups = unitGroups(lines, new Set(units.flatMap(({ unit_id }) => unit_id ?? [])));
    const known = groups.map((group) => ({
      assets: units.filter(({ unit_id }) => group.units.some(({ id }) => id === unit_id)),
      ...words.group(group),
    }));
    const unread = words.group({ whole: null, units: [] });
    return [
      ...known,
      ...units
        .filter((asset) => !known.some(({ assets }) => assets.includes(asset)))
        .map((asset) => ({ assets: [asset], ...unread })),
      ...of.flatMap((asset) =>
        asset.part ? [{ assets: [asset], ...words.part(asset.part) }] : [],
      ),
    ];
  };
}

/**
 * What a listing offers short of all of it, as its badges: "호실 · 7층", "2층 전부(12호)", "건물만 · 땅 제외". `named` says
 * which unit it is, for its owner to tell one of theirs from another: "701호 · 7층", "701호 외 2곳".
 */
export function useOfferedBadges({ scope, assets }: Listing, named = false): string[] {
  const t = useTranslations("listings.offered");
  const offered = useOfferedParts(assets ?? [])(assets ?? []);
  if (scope === "building_only") return [t("buildingOnly")];
  const [part, ...others] = offered;
  if (!part) return scope === "part" ? [t("part")] : [];
  if (named) {
    return others.length > 0
      ? [t("andOthers", { name: part.name, count: others.length })]
      : [part.name, part.floor].filter((word) => word !== null);
  }
  const units = offered.flatMap((one) => one.assets).filter(isUnit).length;
  if (units === 0)
    return [[t("part"), others.length === 0 && part.floor].filter(Boolean).join(" · ")];
  if (others.length > 0) return [t("units", { count: units })];
  return [units > 1 ? part.name : [t("unnamed"), part.floor].filter(Boolean).join(" · ")];
}

/** Whether the land goes with the buildings, in the detail's words: also that its seller never said. */
export function useLandWords(): (listing: Listing) => string | null {
  const t = useTranslations("listings.offered");
  return (listing) => {
    const { category, deal_type, assets } = listing;
    const scope = scopeOf(listing);
    if (category === "land" || scope === "part") return null;
    if (scope === "building_only") return t("buildingOnly");
    if (deal_type === "lease") return scope ? t("allOfBuilding") : null;
    if (scope) return t("landToo");
    return assets?.some(isBuilding) ? t("landUnsaid") : null;
  };
}
