"use client";

import { useTranslations } from "next-intl";
import { Group, type ParcelFact, UNSAID } from "../../fact";
import { day, figure, labelled } from "../../provider-values";
import text from "./ko.json";
import { fetchRegisterMasters, type RegisterMasters } from "./register-masters";

export const registerMasters: ParcelFact<RegisterMasters | null> = {
  id: "registerMasters",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "register-masters", pnu],
    queryFn: ({ signal }) => fetchRegisterMasters(pnu, signal),
    // The 총괄표제부 is a monthly hub.go.kr release.
    staleTime: 60 * 60_000,
  }),
  sections(answer) {
    if (!(answer && answer.records.length > 0)) return [];
    return [
      {
        id: "registerMasters",
        label: text.name,
        content: <RegisterMastersSection masters={answer} />,
      },
    ];
  },
};

/**
 * 총괄표제부 from the register-master lane: each site's totals in the register's own
 * words (주용도, 대지·건축·연면적, 주·부속건축물수, 총주차수, 허가·착공·사용승인일), newest first.
 * A figure the register leaves empty or 0 is not shown.
 */
function RegisterMastersSection({ masters }: { masters: RegisterMasters }) {
  const t = useTranslations("parcel.registerMasters");
  return (
    <Group title={t("title", { count: masters.total })}>
      <ul className="flex flex-col gap-2">
        {masters.records.map((record) => (
          <li
            key={[
              record.main_purpose_name,
              record.total_floor_area_m2,
              record.permit_date,
              record.start_date,
              record.use_approval_date,
              record.plot_area_m2,
            ].join("|")}
            className="rounded-md border border-hairline px-3 py-2 text-body-sm"
          >
            <div className="font-semibold text-ink">{record.main_purpose_name ?? UNSAID}</div>
            <div className="text-muted">
              {labelled(t, [
                ["plotArea", figure(record.plot_area_m2)],
                ["buildingArea", figure(record.building_area_m2)],
                ["floorArea", figure(record.total_floor_area_m2)],
              ])}
            </div>
            <div className="text-muted">
              {labelled(t, [
                ["mainBuildings", figure(record.main_building_count)],
                ["annexBuildings", figure(record.annex_building_count)],
                ["parking", figure(record.parking_count)],
              ])}
            </div>
            <div className="text-muted">
              {labelled(t, [
                ["permitDate", day(record.permit_date)],
                ["startDate", day(record.start_date)],
                ["useApprovalDate", day(record.use_approval_date)],
              ])}
            </div>
          </li>
        ))}
      </ul>
      {masters.total > masters.records.length && (
        <p className="text-caption text-muted">
          {t("more", { shown: masters.records.length, total: masters.total })}
        </p>
      )}
    </Group>
  );
}
