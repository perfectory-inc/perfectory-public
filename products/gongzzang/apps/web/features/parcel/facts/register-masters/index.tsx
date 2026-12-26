/** @jsxImportSource @perfectory/ui */
"use client";

import { useTranslations } from "next-intl";
import { Group, type ParcelFact, Records, UNSAID } from "../../fact";
import { day, figure, labelled, squareMetres } from "../../provider-values";
import text from "./ko.json";
import { fetchRegisterMasters, type RegisterMasters } from "./register-masters";

export const registerMasters: ParcelFact<RegisterMasters | null, "registerMasters"> = {
  id: "registerMasters",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "register-masters", pnu],
    queryFn: ({ signal }) => fetchRegisterMasters(pnu, signal),
    // The 총괄표제부 is a monthly hub.go.kr release.
    staleTime: 60 * 60_000,
  }),
  fold: {
    under: "building",
    say: (answer) =>
      answer && answer.records.length > 0
        ? { summary: null, content: <RegisterMastersSection masters={answer} /> }
        : null,
  },
};

/**
 * 총괄표제부 from the register-master lane: each site's totals in the register's own
 * words (주용도, 대지·건축·연면적, 주·부속건축물수, 총주차수, 허가·착공·사용승인일), newest first.
 * A figure the register leaves empty or 0 is not shown.
 */
function RegisterMastersSection({ masters }: { masters: RegisterMasters }) {
  const t = useTranslations("parcel.registerMasters");
  const { records, total } = masters;
  return (
    <Group title={t("title", { count: total })}>
      <Records
        of={records.map((record) => ({
          title: record.main_purpose_name ?? UNSAID,
          notes: [
            labelled(t, [
              ["plotArea", squareMetres(record.plot_area_m2)],
              ["buildingArea", squareMetres(record.building_area_m2)],
              ["floorArea", squareMetres(record.total_floor_area_m2)],
              ["mainBuildings", figure(record.main_building_count)],
              ["annexBuildings", figure(record.annex_building_count)],
              ["parking", figure(record.parking_count)],
              ["permitDate", day(record.permit_date)],
              ["startDate", day(record.start_date)],
              ["useApprovalDate", day(record.use_approval_date)],
            ]),
          ],
        }))}
        more={total > records.length && t("more", { shown: records.length, total })}
      />
    </Group>
  );
}
