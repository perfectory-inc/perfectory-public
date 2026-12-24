import { useTranslations } from "next-intl";
import type { Building } from "@/lib/api/buildings";
import { formatAreaM2 } from "@/lib/listings/format";

/** A building in the register's words, to be told from its neighbours: its purpose, and its floors, area and year. */
export function useBuildingWords(): (building: Building) => { name: string; facts: string } {
  const t = useTranslations("panels.parcel.summary.buildings");
  return (b) => ({
    name: [b.name, b.purpose].filter(Boolean).join(" · ") || t("fallbackName"),
    facts: [
      b.structure,
      b.total_area_m2 != null ? t("floorArea", { area: formatAreaM2(b.total_area_m2) }) : null,
      b.stories != null
        ? b.below_ground_floors
          ? t("stories", { above: b.stories, below: b.below_ground_floors })
          : t("storiesAbove", { above: b.stories })
        : null,
      b.built_year != null ? t("builtYear", { year: b.built_year }) : null,
    ]
      .filter(Boolean)
      .join(" · "),
  });
}
