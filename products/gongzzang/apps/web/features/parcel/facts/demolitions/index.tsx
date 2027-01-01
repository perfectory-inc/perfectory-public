/** @jsxImportSource @perfectory/ui */
"use client";

import { formatSourceDay } from "@perfectory/korean";
import { useTranslations } from "next-intl";
import { type SectionOf, saidOf } from "@/lib/parcels/parcel";
import { Group, type ParcelFact, Records } from "../../fact";
import { day, squareMetres } from "../../provider-values";
import text from "./ko.json";

type Demolitions = SectionOf<"demolitions">;

export const demolitions: ParcelFact<"demolitions"> = {
  id: "demolitions",
  text,
  fold: {
    under: "permits",
    say(parcel, t) {
      const said = saidOf(parcel, "demolitions");
      if (!said?.records.length) return null;
      return {
        summary: t("title", { count: said.total }),
        content: <DemolitionsSection demolitions={said} />,
      };
    },
  },
};

/** The report's date line: 철거멸실일, or else 철거시작일~철거종료일, or null when it has none. */
function reportDates(record: Demolitions["records"][number]): string | null {
  if (record.demolition_loss_date) return formatSourceDay(record.demolition_loss_date);
  const span = [record.demolition_start_date, record.demolition_end_date].filter(
    (d): d is string => !!d,
  );
  return span.length > 0 ? span.map(formatSourceDay).join("~") : null;
}

/**
 * 없어진 건물, newest first, each in the providers' words. A 철거·멸실 report and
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
          const area = squareMetres(record.total_floor_area_m2);
          const closed = [kind && t("closed", { kind }), day(record.register_closure_date)];
          const [title, also] = reported.length > 0 ? [reported, closed] : [closed, []];
          return {
            title: title.filter(Boolean).join(" · "),
            notes: [
              also.filter(Boolean).join(" "),
              record.main_purpose_name,
              record.structure_name,
              area && t("floorArea", { area }),
              !!record.building_count && t("buildingCount", { count: record.building_count }),
              approved && t("approved", { day: approved }),
            ],
          };
        })}
        more={total > records.length && t("more", { shown: records.length, total })}
      />
    </Group>
  );
}
