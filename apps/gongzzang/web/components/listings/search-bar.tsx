"use client";
import { useTranslations } from "next-intl";
import { SearchBox } from "@/components/listings/search-box";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { DATA_API_SERVING } from "@/lib/search/data-api";
import { useListingsStore } from "@/stores/listings";

/** The map's search: a result opens its panel or moves the map. Hidden until the data API runs. */
export function SearchBar() {
  const t = useTranslations("listings.search");
  const { push } = usePanelStack();
  const focusMap = useListingsStore((state) => state.focusMap);
  if (!DATA_API_SERVING) return null;
  return (
    <SearchBox
      placeholder={t("placeholder")}
      empty={t("empty")}
      onChoose={(found) => ("panel" in found ? push(found.panel) : focusMap(found.focus))}
    />
  );
}
