"use client";

import { useTranslations } from "next-intl";
import { Group, type ParcelFact } from "../../fact";
import { type Demolitions, fetchDemolitions, reportDates } from "./demolitions";
import text from "./ko.json";

export const demolitions: ParcelFact<Demolitions | null> = {
  id: "demolitions",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "demolitions", pnu],
    queryFn: ({ signal }) => fetchDemolitions(pnu, signal),
    // The 철거멸실관리대장 is published monthly and rarely changes.
    staleTime: 60 * 60_000,
  }),
  sections(answer) {
    if (!(answer && answer.records.length > 0)) return [];
    return [
      {
        id: "demolitions",
        label: text.name,
        content: <DemolitionsSection demolitions={answer} />,
      },
    ];
  },
};

/**
 * 멸실된 건물 from the 철거멸실 lane: the parcel's 철거·멸실 reports newest first, each
 * in the provider's words: 철거멸실구분, the date, the building's 주용도·구조·연면적(㎡)·건축물수.
 * A value the source leaves out is not shown.
 */
function DemolitionsSection({ demolitions }: { demolitions: Demolitions }) {
  const t = useTranslations("parcel.demolitions");
  return (
    <Group title={t("title", { count: demolitions.total })} note={t("source")}>
      <ul className="flex flex-col gap-2">
        {demolitions.records.map((record) => (
          <li
            key={[
              record.demolition_kind_name,
              record.demolition_start_date,
              record.demolition_end_date,
              record.demolition_loss_date,
              record.main_purpose_name,
              record.total_floor_area_m2,
            ].join("|")}
            className="rounded-md border border-hairline px-3 py-2 text-body-sm"
          >
            <div className="font-semibold text-ink">
              {[record.demolition_kind_name, reportDates(record)].filter(Boolean).join(" · ")}
            </div>
            <div className="text-muted">
              {[
                record.main_purpose_name,
                record.structure_name,
                record.total_floor_area_m2
                  ? t("floorArea", { area: record.total_floor_area_m2 })
                  : null,
                record.building_count ? t("buildingCount", { count: record.building_count }) : null,
              ]
                .filter(Boolean)
                .join(" · ")}
            </div>
          </li>
        ))}
      </ul>
      {demolitions.total > demolitions.records.length && (
        <p className="text-caption text-muted">
          {t("more", { shown: demolitions.records.length, total: demolitions.total })}
        </p>
      )}
    </Group>
  );
}
