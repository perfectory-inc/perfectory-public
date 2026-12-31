import { formatArea } from "@perfectory/korean";
import type { Building } from "@/lib/api/buildings";
import panelsWords from "@/lib/i18n/messages/panels.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { dayLabel } from "./provider-values";

const useTranslations = translationsFrom(panelsWords);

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
  const approvedOf = ({ approved_at, built_year }: Building) => {
    if (approved_at) return t("approvedOn", { day: dayLabel(approved_at) });
    return built_year != null ? t("builtYear", { year: built_year }) : null;
  };
  return (b) => ({
    approved: approvedOf(b),
    name: b.name || b.purpose || t("fallbackName"),
    facts: [
      b.is_annex ? t("annex") : null,
      (b.name && b.purpose) || null,
      b.structure || null,
      b.total_area_m2 != null ? t("floorArea", { area: formatArea(b.total_area_m2) }) : null,
      b.stories != null
        ? b.below_ground_floors
          ? t("stories", { above: b.stories, below: b.below_ground_floors })
          : t("storiesAbove", { above: b.stories })
        : null,
      approvedOf(b),
    ].filter((fact) => fact !== null),
  });
}
