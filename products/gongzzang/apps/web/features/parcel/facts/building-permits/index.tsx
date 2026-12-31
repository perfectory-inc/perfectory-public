/** @jsxImportSource @perfectory/ui */
"use client";

import { Stack } from "@perfectory/ui";
import { translationsFrom } from "@/lib/i18n/translations";
import { Group, type ParcelFact, Records, UNSAID } from "../../fact";
import { day, dayLabel, figure, labelled, squareMetres } from "../../provider-values";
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

const useTranslations = translationsFrom({ parcel: { buildingPermits: text } });

export const buildingPermits: ParcelFact<BuildingPermits | null, "buildingPermits"> = {
  id: "buildingPermits",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "building-permits", pnu],
    queryFn: ({ signal }) => fetchBuildingPermits(pnu, signal),
    // The 건축인허가 기본개요 is a monthly hub.go.kr release.
    staleTime: 60 * 60_000,
  }),
  fold: {
    under: "permits",
    say(answer, _parcel, t) {
      if (!(answer && hasPermitContent(answer))) return null;
      return {
        summary: answer.total > 0 ? t("title", { count: answer.total }) : text.name,
        content: <BuildingPermitsSection permits={answer} />,
      };
    },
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
    <Stack gap="24">
      {permits.records.length > 0 && <PermitsGroup permits={permits} />}
      {PERMIT_DETAILS.map(({ key, head, fields }) => (
        <PermitDetailGroup key={key} permits={permits} detail={key} head={head} fields={fields} />
      ))}
    </Stack>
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
    if (field.endsWith("_m2")) return squareMetres(raw);
    return raw && PERMIT_DETAIL_DATES.has(field) ? dayLabel(raw) : figure(raw);
  };
  const { records, total } = listed;
  return (
    <Group title={t(`${detail}.title`, { count: total })}>
      <Records
        of={records.map((record) => ({
          title:
            head
              .map((field) => record[field])
              .filter(Boolean)
              .join(" · ") || UNSAID,
          notes: [
            labelled(
              t,
              fields.map((field) => [
                `${detail}.${field}` as Parameters<typeof t>[0],
                value(record, field),
              ]),
            ),
          ],
        }))}
        more={total > records.length && t("more", { shown: records.length, total })}
      />
    </Group>
  );
}

/** The parcel's permits (기본개요), newest first. */
function PermitsGroup({ permits }: { permits: BuildingPermits }) {
  const t = useTranslations("parcel.buildingPermits");
  const { records, total } = permits;
  return (
    <Group title={t("title", { count: total })}>
      <Records
        of={records.map((record) => ({
          title:
            [record.arch_kind_name, record.main_purpose_name].filter(Boolean).join(" · ") || UNSAID,
          notes: [
            labelled(t, [
              ["plotArea", squareMetres(record.plot_area_m2)],
              ["buildingArea", squareMetres(record.building_area_m2)],
              ["floorArea", squareMetres(record.total_floor_area_m2)],
              ["permitDate", day(record.permit_date)],
              ["startScheduledDate", day(record.start_scheduled_date)],
              ["startDelayedDate", day(record.start_delayed_date)],
              ["startActualDate", day(record.start_actual_date)],
              ["useApprovalDate", day(record.use_approval_date)],
              ["indoorSelfParking", figure(record.indoor_self_parking_count)],
              ["outdoorSelfParking", figure(record.outdoor_self_parking_count)],
              ["indoorMechanicalParking", figure(record.indoor_mechanical_parking_count)],
            ]),
          ],
        }))}
        more={total > records.length && t("more", { shown: records.length, total })}
      />
    </Group>
  );
}
