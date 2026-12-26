/** @jsxImportSource @perfectory/ui */
"use client";

import { Stack, Text } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { fetchNearby, type Nearby } from "@/lib/search/data-api";
import { type ParcelFact, Rows } from "../../fact";
import text from "./ko.json";
import { Stores } from "./stores";

/** The kinds of facility the panel has a word for. */
const KINDS = ["airport", "railway_station", "subway_station", "school", "university"] as const;
/** Those the folded row names, the first there is. */
const GIST = ["railway_station", "subway_station", "airport"] as const;

const nearestOf = ({ nearest }: Nearby, kind: string) => nearest.find((one) => one.kind === kind);

/** A distance in the panel's words: metres below 1 km, else km to one decimal. */
const distanceLabel = (metres: number): string =>
  metres < 1000 ? `${metres}m` : `${(metres / 1000).toFixed(1)}km`;

export const nearby: ParcelFact<Nearby | null> = {
  id: "nearby",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "nearby", pnu],
    queryFn: ({ signal }) => fetchNearby(pnu, undefined, signal),
    // The facility files change monthly at the most.
    staleTime: 60 * 60_000,
  }),
  fold: {
    under: "nearby",
    say(answer, { pnu }, t) {
      if (!answer) return null;
      const near = GIST.flatMap((kind) => nearestOf(answer, kind) ?? [])[0];
      const gates = answer.highway_access_points.total;
      return {
        summary: [
          near && `${t(near.kind)} ${distanceLabel(near.distance_m)}`,
          gates > 0 && t("highwayShort", { count: gates }),
        ]
          .filter(Boolean)
          .join(" · "),
        content: <NearbySection pnu={pnu} nearby={answer} />,
      };
    },
  },
};

/**
 * The nearest facility of each kind in the providers' words with its distance, the 고속도로 출입시설 of the parcel's 시군구 and
 * the 상가 around it. A kind the files have nothing of is not shown; a parcel whose point is not known says so, since nothing
 * shown would read as nothing near.
 */
function NearbySection({ pnu, nearby }: { pnu: string; nearby: Nearby }) {
  const t = useTranslations("parcel.nearby");
  const rows: [string, ReactNode][] = KINDS.flatMap((kind): [string, ReactNode][] => {
    const point = nearestOf(nearby, kind);
    if (!point) return [];
    const name = [point.name, point.detail].filter(Boolean).join(" · ") || t("unnamed");
    return [[t(kind), t("point", { name, distance: distanceLabel(point.distance_m) })]];
  });
  const { total, records } = nearby.highway_access_points;
  if (records.length > 0) {
    rows.push([
      t("highway", { count: total }),
      records.map((r) => [r.route_name, r.facility_name].filter(Boolean).join(" ")).join(" · "),
    ]);
  }
  return (
    <Stack gap="24">
      {!nearby.located && (
        <Text as="p" typography="body-small" color="tertiary">
          {t("notLocated")}
        </Text>
      )}
      {rows.length > 0 && <Rows rows={rows} />}
      {nearby.stores.length > 0 && <Stores pnu={pnu} around={nearby.stores} />}
    </Stack>
  );
}
