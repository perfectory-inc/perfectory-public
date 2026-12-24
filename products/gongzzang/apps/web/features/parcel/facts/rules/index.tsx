"use client";

import { groupBy } from "es-toolkit";
import { useTranslations } from "next-intl";
import type { ParcelDocument } from "@/lib/api/parcels";
import {
  ZONING_FAMILIES,
  ZONING_PENDING_LAYER_CODES,
  zoningFamilyOf,
} from "@/lib/map/zoning-families";
import { Group, type ParcelFact } from "../../fact";
import text from "./ko.json";
import {
  fetchRegulationZones,
  type RegulationZone,
  type RegulationZones,
} from "./regulation-zones";

export const rules: ParcelFact<RegulationZones | null> = {
  id: "rules",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "regulation-zones", pnu],
    queryFn: ({ signal }) => fetchRegulationZones(pnu, signal),
    // The lane changes when a 용도지역지구 release does, once a month.
    staleTime: 60 * 60_000,
  }),
  sections(answer, { data }) {
    if ((data.zonings?.length ?? 0) === 0 && !answer) return [];
    const content = <RulesSection data={data} mapZones={answer ?? null} />;
    return [{ id: "rules", label: text.name, content }];
  },
};

function RulesSection({
  data,
  mapZones,
}: {
  data: ParcelDocument;
  mapZones: RegulationZones | null;
}) {
  const t = useTranslations("parcel.rules");
  return (
    <div>
      {(data.zonings?.length ?? 0) > 0 && (
        <Group title={t("zoning")} note={t("zoningSource")}>
          <ul className="flex flex-col gap-1.5 text-body-sm">
            {(data.zonings ?? []).map((zone) => (
              <li key={zone.zone_code} className="flex items-center justify-between gap-2">
                <span className="text-ink">{zone.zone_name}</span>
                {(zone.inclusion_code === "1" || zone.inclusion_code === "2") && (
                  <span className="rounded border border-hairline px-1.5 text-caption text-muted">
                    {zone.inclusion_code === "1" ? t("included") : t("conflicting")}
                  </span>
                )}
              </li>
            ))}
          </ul>
        </Group>
      )}
      {mapZones !== null && <MapZonesGroup zones={mapZones} />}
    </div>
  );
}

/**
 * 지도 규제 구역: the zones the Foundation found covering part of the parcel, by
 * family in the map toggles' order, each in the provider's layer and zone names, with the newest
 * release date among them; and which layers are still not collected.
 */
function MapZonesGroup({ zones }: { zones: RegulationZones }) {
  const t = useTranslations("parcel.rules");
  const tMap = useTranslations("map.zoning");
  const byFamily = groupBy(zones.zones, (zone) => zoningFamilyOf(zone.layer_code) ?? "other");
  const groups = [
    ...ZONING_FAMILIES.map(({ key }) => [tMap(`families.${key}`), byFamily[key]] as const),
    [t("otherFamily"), byFamily.other] as const,
  ].filter((group): group is readonly [string, RegulationZone[]] => (group[1]?.length ?? 0) > 0);
  const pending = ZONING_PENDING_LAYER_CODES.map((code) => tMap(`pendingLayers.${code}`)).join("·");
  const asOf = zones.zones
    .map((zone) => zone.release_date)
    .filter((date): date is string => !!date)
    .sort()
    .at(-1);
  const more = zones.zoneTotal - zones.zones.length;
  return (
    <Group title={t("mapZones")} note={asOf ? t("mapZonesAsOf", { date: asOf }) : undefined}>
      {groups.map(([label, list]) => (
        <div key={label} className="flex flex-col gap-1">
          <h4 className="text-caption text-muted">{label}</h4>
          <ul className="flex flex-col gap-1 text-body-sm">
            {list.map((zone) => (
              <li key={zone.zone_id} className="flex items-baseline justify-between gap-2">
                <span className="text-ink">
                  {zone.zone_name || zone.layer_name || zone.layer_code}
                </span>
                <span className="text-caption text-muted">
                  {zone.layer_name ?? zone.layer_code}
                </span>
              </li>
            ))}
          </ul>
        </div>
      ))}
      {more > 0 && <p className="text-caption text-muted">{t("mapZonesMore", { count: more })}</p>}
      <p className="text-caption text-muted">{t("pendingNote", { layers: pending })}</p>
    </Group>
  );
}
