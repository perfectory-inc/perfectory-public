/** @jsxImportSource @perfectory/ui */
"use client";

import { translationsFrom } from "@/lib/i18n/translations";
import { Group, type ParcelFact, Records } from "../../fact";
import { day, filled } from "../../provider-values";
import { type Demolitions, fetchDemolitions, reportDates } from "./demolitions";
import text from "./ko.json";

const useTranslations = translationsFrom({ parcel: { demolitions: text } });

export const demolitions: ParcelFact<Demolitions | null, "demolitions"> = {
  id: "demolitions",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "demolitions", pnu],
    queryFn: ({ signal }) => fetchDemolitions(pnu, signal),
    // Both registers are published monthly and rarely change.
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
 * 없어진 건물 from the 철거멸실 lane, newest first, each in the providers' words. A 철거·멸실 report and
 * the closing of a 건축물대장 are two facts: a building only the register closed is not said to be
 * demolished, and each date stands beside the fact it is of. A value the source leaves out is not shown.
 */
function DemolitionsSection({ demolitions }: { demolitions: Demolitions }) {
  const t = useTranslations("parcel.demolitions");
  const { records, total } = demolitions;
  return (
    <Group title={t("title", { count: total })} note={t("source")}>
      <Records
        of={records.map((record) => {
          const kind = record.register_closure_kind_name;
          const approved = day(record.use_approval_date);
          const reported = [record.demolition_kind_name, reportDates(record)].filter(Boolean);
          const closed = [kind && t("closed", { kind }), day(record.register_closure_date)];
          const [title, also] = reported.length > 0 ? [reported, closed] : [closed, []];
          return {
            title: title.filter(Boolean).join(" · "),
            notes: [
              also.filter(Boolean).join(" "),
              record.main_purpose_name,
              record.structure_name,
              filled(record.total_floor_area_m2) &&
                t("floorArea", { area: record.total_floor_area_m2 }),
              filled(record.building_count) && t("buildingCount", { count: record.building_count }),
              approved && t("approved", { day: approved }),
            ],
          };
        })}
        more={total > records.length && t("more", { shown: records.length, total })}
      />
    </Group>
  );
}
