import { formatArea } from "@perfectory/korean";
import { useTranslations } from "next-intl";
import type { Building } from "@/lib/api/buildings";

/** A building in the register's words, to be told from its neighbours: its name, or its purpose where it has none, and the rest. */
export function useBuildingWords(): (building: Building) => { name: string; facts: string[] } {
  const t = useTranslations("panels.parcel.buildings");
  return (b) => ({
    name: b.name || b.purpose || t("fallbackName"),
    facts: [
      (b.name && b.purpose) || null,
      b.structure || null,
      b.total_area_m2 != null ? t("floorArea", { area: formatArea(b.total_area_m2) }) : null,
      b.stories != null
        ? b.below_ground_floors
          ? t("stories", { above: b.stories, below: b.below_ground_floors })
          : t("storiesAbove", { above: b.stories })
        : null,
      b.built_year != null ? t("builtYear", { year: b.built_year }) : null,
    ].filter((fact) => fact !== null),
  });
}
