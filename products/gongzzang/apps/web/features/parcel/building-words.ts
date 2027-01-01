import { formatArea, formatSourceDay } from "@perfectory/korean";
import { useTranslations } from "next-intl";
import type { Building } from "@/lib/parcels/parcel";

/**
 * A building in the register's words, to be told from its neighbours: its name, or its purpose where it has none, and
 * the rest. `approved`, among them, is as true of a part of it.
 */
export function useBuildingWords(): (building: Building) => {
  name: string;
  facts: string[];
  approved: string | null;
} {
  const t = useTranslations("panels.parcel.buildings");
  const approvedOf = ({ approval_date, built_year }: Building) => {
    if (approval_date) return t("approvedOn", { day: formatSourceDay(approval_date) });
    return built_year != null ? t("builtYear", { year: built_year }) : null;
  };
  return (b) => ({
    approved: approvedOf(b),
    name: b.dong_name || b.purpose_name || t("fallbackName"),
    facts: [
      b.is_annex ? t("annex") : null,
      (b.dong_name && b.purpose_name) || null,
      b.structure_name || null,
      b.floor_area_m2 != null ? t("floorArea", { area: formatArea(b.floor_area_m2) }) : null,
      b.stories != null
        ? b.below_ground_floors
          ? t("stories", { above: b.stories, below: b.below_ground_floors })
          : t("storiesAbove", { above: b.stories })
        : null,
      approvedOf(b),
    ].filter((fact) => fact !== null),
  });
}
