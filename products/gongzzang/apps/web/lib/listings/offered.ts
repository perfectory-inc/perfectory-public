import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { parcelBuildingsQuery } from "@/components/panels/parcel/queries";
import type { Asset } from "@/lib/listings/asset-fields";
import type { Listing } from "@/lib/listings/platform";
import { isBuilding, isUnit } from "@/lib/listings/schema";
import { type UnitWords, unitsOf, useUnitWords } from "@/lib/listings/units";

/** The units of a parcel a listing offers and the part of a building it does, each in words; none for whole buildings. */
export function useOfferedParts(assets: readonly Asset[]): (UnitWords & { asset: Asset })[] {
  const t = useTranslations("listings.offered");
  const words = useUnitWords();
  const named = assets.find(({ unit_id, pnu }) => unit_id && pnu);
  const register = useQuery({
    ...parcelBuildingsQuery(named?.pnu ?? ""),
    enabled: named !== undefined,
  }).data;
  const units = register ? unitsOf(register) : [];
  return assets.flatMap((asset) => {
    if (asset.part) return [{ asset, ...words.part(asset.part) }];
    if (!isUnit(asset)) return [];
    const unit = units.find(({ id }) => id === asset.unit_id);
    const unread: UnitWords = { name: t("unnamed"), floor: null, area_m2: null, facts: [] };
    return [{ asset, ...(unit ? words.unit(unit) : unread) }];
  });
}

/** What a listing offers short of all of it, as its badges: "호실 · 7층", "건물만 · 땅 제외". */
export function useOfferedBadges({ scope, assets }: Listing): string[] {
  const t = useTranslations("listings.offered");
  const [part, ...others] = useOfferedParts(assets ?? []);
  if (scope === "building_only") return [t("buildingOnly")];
  if (!part) return scope === "part" ? [t("part")] : [];
  if (others.length > 0) return [t("units", { count: others.length + 1 })];
  return [[t(isUnit(part.asset) ? "unnamed" : "part"), part.floor].filter(Boolean).join(" · ")];
}

/** Whether the land goes with the buildings, in the detail's words: also that its seller never said. */
export function useLandWords(): (listing: Listing) => string | null {
  const t = useTranslations("listings.offered");
  return ({ scope, category, deal_type, assets }) => {
    if (category === "land" || scope === "part") return null;
    if (scope === "building_only") return t("buildingOnly");
    if (deal_type === "lease") return scope ? t("allOfBuilding") : null;
    if (scope) return t("landToo");
    return assets?.some(isBuilding) ? t("landUnsaid") : null;
  };
}
