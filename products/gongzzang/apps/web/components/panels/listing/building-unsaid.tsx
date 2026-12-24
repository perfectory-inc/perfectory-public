import { useQueries } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import {
  askedOnce,
  parcelBuildingsQuery,
  registeredBuildings,
} from "@/components/panels/parcel/queries";
import { formatArea } from "@/lib/listings/format";

/** That a factory's or warehouse's listing names no building, beside what the register says stands on its parcels. */
export function BuildingUnsaid({ pnus }: { pnus: readonly string[] }): string {
  const t = useTranslations("listings.detail");
  const reads = useQueries({
    queries: pnus.map((pnu) => ({ ...parcelBuildingsQuery(pnu), retry: askedOnce })),
  });
  const registered = reads.map(registeredBuildings);
  if (registered.includes(undefined)) return t("buildingUnsaid");
  const buildings = registered.flatMap((there) => there ?? []);
  if (buildings.length === 0) return t("buildingUnsaidNone");
  const area = buildings.reduce((sum, { total_area_m2 }) => sum + (total_area_m2 ?? 0), 0);
  const found = [t("buildingCount", { count: buildings.length }), area > 0 && formatArea(area)];
  return t("buildingUnsaidRegistered", { found: found.filter(Boolean).join(" · ") });
}
