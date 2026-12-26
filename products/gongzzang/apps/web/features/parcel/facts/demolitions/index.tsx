/** @jsxImportSource @perfectory/ui */
"use client";

import { useTranslations } from "next-intl";
import { Group, type ParcelFact, Records } from "../../fact";
import { type Demolitions, fetchDemolitions, reportDates } from "./demolitions";
import text from "./ko.json";

export const demolitions: ParcelFact<Demolitions | null, "demolitions"> = {
  id: "demolitions",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "demolitions", pnu],
    queryFn: ({ signal }) => fetchDemolitions(pnu, signal),
    // The 철거멸실관리대장 is published monthly and rarely changes.
    staleTime: 60 * 60_000,
  }),
  fold: {
    under: "permits",
    say(answer, _parcel, t) {
      if (!(answer && answer.records.length > 0)) return null;
      return {
        summary: t("title", { count: answer.total }),
        content: <DemolitionsSection demolitions={answer} />,
      };
    },
  },
};

/**
 * 멸실된 건물 from the 철거멸실 lane: the parcel's 철거·멸실 reports newest first, each
 * in the provider's words: 철거멸실구분, the date, the building's 주용도·구조·연면적(㎡)·건축물수.
 * A value the source leaves out is not shown.
 */
function DemolitionsSection({ demolitions }: { demolitions: Demolitions }) {
  const t = useTranslations("parcel.demolitions");
  const { records, total } = demolitions;
  return (
    <Group title={t("title", { count: total })} note={t("source")}>
      <Records
        of={records.map((record) => ({
          title: [record.demolition_kind_name, reportDates(record)].filter(Boolean).join(" · "),
          notes: [
            record.main_purpose_name,
            record.structure_name,
            record.total_floor_area_m2 && t("floorArea", { area: record.total_floor_area_m2 }),
            record.building_count && t("buildingCount", { count: record.building_count }),
          ],
        }))}
        more={total > records.length && t("more", { shown: records.length, total })}
      />
    </Group>
  );
}
