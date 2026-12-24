"use client";

import { useTranslations } from "next-intl";
import { Facts } from "@/components/panels/facts";
import type { Building, BuildingsResponse } from "@/lib/api/buildings";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useBuildingWords } from "../../building-words";
import { Group, type Parcel, type ParcelFact } from "../../fact";
import { parcelBuildingsQuery } from "../../queries";
import text from "./ko.json";

/** Answered with none, not still asked for or failed, under the number the parcel has now: a retired one has none. */
function hasNoBuilding({ pnu, place }: Parcel, answer: BuildingsResponse | undefined): boolean {
  if (!answer || place?.current_code !== pnu) return false;
  return answer.buildings.length + answer.unlinked_units.length === 0;
}

export const buildings: ParcelFact<BuildingsResponse> = {
  id: "buildings",
  text,
  query: parcelBuildingsQuery,
  sections(answer, parcel) {
    const listed = answer?.buildings ?? [];
    const landRights = parcel.data.land_right_total ?? 0;
    const none = hasNoBuilding(parcel, answer);
    if (listed.length === 0 && landRights === 0 && !none) return [];
    const content = (
      <BuildingsSection pnu={parcel.pnu} buildings={listed} none={none} landRights={landRights} />
    );
    return [{ id: "buildings", label: text.name, content }];
  },
};

function BuildingsSection({
  pnu,
  buildings,
  none,
  landRights,
}: {
  pnu: string;
  buildings: Building[];
  /** The register names no building here. */
  none: boolean;
  landRights: number;
}) {
  const t = useTranslations("parcel.buildings");
  const words = useBuildingWords();
  const { push } = usePanelStack();
  return (
    <div>
      {none && (
        <Group title={t("name")}>
          <p className="text-body-sm text-muted">{t("list.none")}</p>
        </Group>
      )}
      {buildings.length > 0 && (
        <Group title={t("title", { count: buildings.length })} note={t("source")}>
          <ul className="flex flex-col gap-2">
            {buildings.map((b) => {
              const { name, facts } = words(b);
              return (
                <li key={b.id} className="rounded-md border border-hairline px-3 py-2 text-body-sm">
                  <div className="font-semibold text-ink">{name}</div>
                  <div className="text-muted">
                    <Facts of={facts} />
                  </div>
                </li>
              );
            })}
          </ul>
          <div className="flex gap-2">
            <button
              type="button"
              onClick={() => push({ kind: "parcel", id: pnu, view: "buildings" })}
              className="rounded-md border border-hairline px-3 py-1.5 text-caption hover:bg-surface-cream-strong"
            >
              {t("units")} ›
            </button>
            <button
              type="button"
              onClick={() => push({ kind: "parcel", id: pnu, view: "floors" })}
              className="rounded-md border border-hairline px-3 py-1.5 text-caption hover:bg-surface-cream-strong"
            >
              {t("floors")} ›
            </button>
          </div>
        </Group>
      )}
      {landRights > 0 && (
        <Group title={t("landRights")} note={t("landRightsSource")}>
          <p className="text-body-sm text-ink">{t("landRightCount", { count: landRights })}</p>
        </Group>
      )}
    </div>
  );
}
