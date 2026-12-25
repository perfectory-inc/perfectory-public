/** @jsxImportSource @perfectory/ui */
"use client";

import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { type ParcelFact, Rows } from "../../fact";
import text from "./ko.json";
import { distanceLabel, fetchNearby, NEAREST, type Nearby } from "./nearby";

export const nearby: ParcelFact<Nearby | null> = {
  id: "nearby",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "nearby", pnu],
    queryFn: ({ signal }) => fetchNearby(pnu, signal),
    // Computed in Gold from the facility files (the school file monthly, the others yearly or irregularly)
    // and the quarterly 상가 file.
    staleTime: 60 * 60_000,
  }),
  fold: {
    under: "nearby",
    say(answer, _parcel, t) {
      if (!answer) return null;
      const near = (["railway_station", "subway_station", "airport"] as const).find(
        (key) => answer[key],
      );
      const gates = answer.highway_access_points?.total ?? 0;
      return {
        summary: [
          near && `${t(near)} ${distanceLabel(answer[near]?.distance_m ?? 0)}`,
          gates > 0 && t("highwayShort", { count: gates }),
        ]
          .filter(Boolean)
          .join(" · "),
        content: <NearbySection nearby={answer} />,
      };
    },
  },
};

/**
 * 주변 from the nearby lane: the nearest 공항·철도역·도시철도역·초중등학교·대학 in the
 * providers' words with the distance from the parcel's centroid, the 상가 around it and the 고속도로
 * 출입시설 of its 시군구. An entry the files have nothing for is not shown.
 */
function NearbySection({ nearby }: { nearby: Nearby }) {
  const t = useTranslations("parcel.nearby");
  const rows: [string, ReactNode][] = NEAREST.flatMap((key) => {
    const point = nearby[key];
    if (!point) return [];
    const detail =
      "route_name" in point
        ? point.route_name
        : "school_level" in point
          ? point.school_level
          : "school_kind" in point
            ? point.school_kind
            : null;
    const name = [point.name, detail].filter(Boolean).join(" · ") || t("unnamed");
    return [
      [t(key), t("point", { name, distance: distanceLabel(point.distance_m) })] as [
        string,
        ReactNode,
      ],
    ];
  });
  rows.push([t("stores"), t("storeCount", { count: nearby.commercial_store_count })]);
  const access = nearby.highway_access_points;
  if (access && access.records.length > 0) {
    rows.push([
      t("highway", { count: access.total }),
      access.records
        .map((r) => [r.route_name, r.facility_name].filter(Boolean).join(" "))
        .join(" · "),
    ]);
  }
  return <Rows rows={rows} />;
}
