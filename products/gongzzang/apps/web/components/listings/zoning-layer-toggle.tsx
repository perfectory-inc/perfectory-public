"use client";
import { MAP_LAYER_COLORS } from "@gongzzang/ui/tokens/map";
import { Check, Layers } from "lucide-react";
import { useTranslations } from "next-intl";
import { useEffect, useId, useState } from "react";
import { foundationVectorUnitLayerIds } from "@/lib/map/foundation-vector-fill-layers";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";
import {
  ZONING_FAMILIES,
  type ZoningFamilyKey,
  zoningFamilyPending,
  zoningLayerFilter,
  zoningPendingLayers,
} from "@/lib/map/zoning-families";

/** The families the map can draw something of. */
const DRAWN = ZONING_FAMILIES.filter(({ key }) => zoningFamilyPending(key) !== "all");

/**
 * The regulation zones a visitor lays over the map: one button, and behind it a family a line with the colour the map
 * draws it in, all off at first. Pressing one widens the zoning layers' filter; the layers stay visible so their tiles
 * keep loading for the parcel panel. Rendered only when the map carries the `zoning` layers.
 */
export function ZoningLayerToggle({ mapbox }: { mapbox: MapboxGLLike }) {
  const t = useTranslations("map.zoning");
  const id = useId();
  const [open, setOpen] = useState(false);
  const [enabled, setEnabled] = useState<ReadonlySet<ZoningFamilyKey>>(() => new Set());

  useEffect(() => {
    const filter = zoningLayerFilter(enabled);
    for (const layerId of foundationVectorUnitLayerIds(mapbox, "zoning")) {
      mapbox.setFilter?.(layerId, filter);
    }
  }, [mapbox, enabled]);

  const toggle = (key: ZoningFamilyKey) =>
    setEnabled((previous) => {
      const next = new Set(previous);
      if (!next.delete(key)) next.add(key);
      return next;
    });

  return (
    <div className="pointer-events-auto absolute top-2 left-2 z-10 flex max-h-[calc(100%-1rem)] flex-col items-start gap-1">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen(!open)}
        className="flex min-h-11 shrink-0 items-center gap-2 rounded-md border border-hairline bg-canvas px-3 text-body-sm font-medium text-ink shadow-soft"
      >
        <Layers className="h-4 w-4" aria-hidden="true" />
        {t("legend")}
        {enabled.size > 0 && ` ${enabled.size}`}
      </button>
      <fieldset
        id={id}
        hidden={!open}
        className="min-h-0 w-56 overflow-y-auto rounded-md border border-hairline bg-canvas py-1 shadow-soft"
      >
        <legend className="sr-only">{t("legend")}</legend>
        {DRAWN.map(({ key }) => {
          const pressed = enabled.has(key);
          const missing = zoningPendingLayers(key);
          return (
            <button
              key={key}
              type="button"
              aria-pressed={pressed}
              onClick={() => toggle(key)}
              className="flex min-h-11 w-full items-center gap-2.5 px-3 py-1.5 text-left text-body-sm text-ink hover:bg-surface-soft"
            >
              <span
                aria-hidden="true"
                className="h-3.5 w-3.5 shrink-0 rounded-sm"
                style={{ backgroundColor: MAP_LAYER_COLORS.zoning[key] }}
              />
              <span className="flex-1">
                {t(`families.${key}`)}
                {pressed && missing.length > 0 && (
                  <span className="block text-caption text-muted">
                    {t("notYet", {
                      layers: missing.map((code) => t(`pendingLayers.${code}`)).join("·"),
                    })}
                  </span>
                )}
              </span>
              {pressed && <Check className="h-4 w-4 shrink-0" aria-hidden="true" />}
            </button>
          );
        })}
      </fieldset>
    </div>
  );
}
