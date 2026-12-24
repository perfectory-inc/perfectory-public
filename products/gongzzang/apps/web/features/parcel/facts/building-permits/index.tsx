"use client";

import { useTranslations } from "next-intl";
import { Group, type ParcelFact, UNSAID } from "../../fact";
import { day, dayLabel, figure, labelled } from "../../provider-values";
import {
  type BuildingPermits,
  fetchBuildingPermits,
  hasPermitContent,
  PERMIT_DETAIL_DATES,
  PERMIT_DETAILS,
  type PermitDetailKey,
  type PermitDetailRecord,
  permitDetail,
} from "./building-permits";
import text from "./ko.json";

export const buildingPermits: ParcelFact<BuildingPermits | null> = {
  id: "buildingPermits",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "building-permits", pnu],
    queryFn: ({ signal }) => fetchBuildingPermits(pnu, signal),
    // The 건축인허가 기본개요 is a monthly hub.go.kr release.
    staleTime: 60 * 60_000,
  }),
  sections(answer) {
    if (!(answer && hasPermitContent(answer))) return [];
    return [
      {
        id: "buildingPermits",
        label: text.name,
        content: <BuildingPermitsSection permits={answer} />,
      },
    ];
  },
};

/**
 * 건축인허가 from the building-permit lane: each permit in the register's own words
 * (건축구분·주용도, 대지·건축·연면적, 건축허가·착공예정·착공연기·실제착공·사용승인일, and its 주차장
 * 옥내자주식·옥외자주식·옥내기계식대수), newest first.
 * A figure the register leaves empty or 0 is not shown.
 */
function BuildingPermitsSection({ permits }: { permits: BuildingPermits }) {
  return (
    <>
      {permits.records.length > 0 && <PermitsGroup permits={permits} />}
      {PERMIT_DETAILS.map(({ key, head, fields }) => (
        <PermitDetailGroup key={key} permits={permits} detail={key} head={head} fields={fields} />
      ))}
    </>
  );
}

/**
 * One other file of the permit family on the parcel: its rows in the register's own
 * words, the heading fields unlabelled and the rest labelled. A figure left empty or 0 is not shown.
 */
function PermitDetailGroup({
  permits,
  detail,
  head,
  fields,
}: {
  permits: BuildingPermits;
  detail: PermitDetailKey;
  head: readonly string[];
  fields: readonly string[];
}) {
  const t = useTranslations("parcel.buildingPermits");
  const listed = permitDetail(permits, detail);
  if (!listed) return null;
  const value = (record: PermitDetailRecord, field: string) => {
    const raw = record[field];
    return raw && PERMIT_DETAIL_DATES.has(field) ? dayLabel(raw) : raw;
  };
  const key = (record: PermitDetailRecord, index: number) =>
    [index, ...head.map((f) => record[f]), ...fields.map((f) => record[f])].join("|");
  return (
    <Group title={t(`${detail}.title`, { count: listed.total })}>
      <ul className="flex flex-col gap-2">
        {listed.records.map((record, index) => {
          const said = labelled(
            t,
            fields.map((field) => [`${detail}.${field}`, figure(value(record, field))]),
          );
          return (
            <li
              key={key(record, index)}
              className="rounded-md border border-hairline px-3 py-2 text-body-sm"
            >
              <div className="font-semibold text-ink">
                {head
                  .map((f) => record[f])
                  .filter(Boolean)
                  .join(" · ") || UNSAID}
              </div>
              {said && <div className="text-muted">{said}</div>}
            </li>
          );
        })}
      </ul>
      {listed.total > listed.records.length && (
        <p className="text-caption text-muted">
          {t("more", { shown: listed.records.length, total: listed.total })}
        </p>
      )}
    </Group>
  );
}

/** The parcel's permits (기본개요), newest first. */
function PermitsGroup({ permits }: { permits: BuildingPermits }) {
  const t = useTranslations("parcel.buildingPermits");
  return (
    <Group title={t("title", { count: permits.total })}>
      <ul className="flex flex-col gap-2">
        {permits.records.map((record) => (
          <li
            key={[
              record.arch_kind_name,
              record.main_purpose_name,
              record.total_floor_area_m2,
              record.permit_date,
              record.start_actual_date,
              record.use_approval_date,
              record.plot_area_m2,
            ].join("|")}
            className="rounded-md border border-hairline px-3 py-2 text-body-sm"
          >
            <div className="font-semibold text-ink">
              {[record.arch_kind_name, record.main_purpose_name].filter(Boolean).join(" · ") ||
                UNSAID}
            </div>
            <div className="text-muted">
              {labelled(t, [
                ["plotArea", figure(record.plot_area_m2)],
                ["buildingArea", figure(record.building_area_m2)],
                ["floorArea", figure(record.total_floor_area_m2)],
              ])}
            </div>
            <div className="text-muted">
              {labelled(t, [
                ["permitDate", day(record.permit_date)],
                ["startScheduledDate", day(record.start_scheduled_date)],
                ["startDelayedDate", day(record.start_delayed_date)],
                ["startActualDate", day(record.start_actual_date)],
                ["useApprovalDate", day(record.use_approval_date)],
              ])}
            </div>
            <div className="text-muted">
              {labelled(t, [
                ["indoorSelfParking", figure(record.indoor_self_parking_count)],
                ["outdoorSelfParking", figure(record.outdoor_self_parking_count)],
                ["indoorMechanicalParking", figure(record.indoor_mechanical_parking_count)],
              ])}
            </div>
          </li>
        ))}
      </ul>
      {permits.total > permits.records.length && (
        <p className="text-caption text-muted">
          {t("more", { shown: permits.records.length, total: permits.total })}
        </p>
      )}
    </Group>
  );
}
