/** @jsxImportSource @perfectory/ui */
"use client";

import { Stack, Text } from "@perfectory/ui";
import type { ReactNode } from "react";
import { translationsFrom } from "@/lib/i18n/translations";
import { placeOf } from "@/lib/parcels/place";
import { fetchNearby, type Nearby } from "@/lib/search/data-api";
import { Group, type ParcelFact, Quiet, Rows } from "../../fact";
import text from "./ko.json";
import { Stores } from "./stores";

const useTranslations = translationsFrom({ parcel: { nearby: text } });

/** The kinds of facility the panel has a word for. */
const KINDS = ["airport", "railway_station", "subway_station", "school", "university"] as const;
/** The stations of either kind: the folded row names the nearer. */
const STATIONS = ["railway_station", "subway_station"];

const nearestOf = ({ nearest }: Nearby, kind: string) => nearest.find((one) => one.kind === kind);

/** A distance in the panel's words: metres below 1 km, else km to one decimal. */
const distanceLabel = (metres: number): string =>
  metres < 1000 ? `${metres}m` : `${(metres / 1000).toFixed(1)}km`;

/** The access points a highway at a time, since a name alone can be on two of them. */
function byRoute(records: Nearby["highway_access_points"]["records"], unnamed: string) {
  const routes = new Map<string, string[]>();
  for (const { route_name, facility_name } of records) {
    const route = route_name ?? unnamed;
    routes.set(route, [...(routes.get(route) ?? []), facility_name ?? unnamed]);
  }
  return [...routes].map(([route, names]): [string, string] => [route, names.join(" · ")]);
}

export const nearby: ParcelFact<Nearby | null, "nearby"> = {
  id: "nearby",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "nearby", pnu],
    queryFn: async ({ client, signal }) =>
      fetchNearby((await placeOf(client, pnu)).place_id, undefined, signal),
    // The facility files change monthly at the most.
    staleTime: 60 * 60_000,
  }),
  fold: {
    under: "nearby",
    say(answer, { pnu }, t) {
      if (!answer) return null;
      const [station] = answer.nearest
        .filter(({ kind }) => STATIONS.includes(kind))
        .sort((one, other) => one.distance_m - other.distance_m);
      const near = station ?? nearestOf(answer, "airport");
      const gates = answer.highway_access_points.total;
      return {
        summary: [
          near &&
            `${station?.name || t(near.kind as (typeof KINDS)[number])} ${distanceLabel(near.distance_m)}`,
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
  return (
    <Stack gap="24">
      {!nearby.located && (
        <Text as="p" typography="body-small" color="tertiary">
          {t("notLocated")}
        </Text>
      )}
      {rows.length > 0 && <Rows rows={rows} />}
      {records.length > 0 && (
        <Group title={t("highway", { count: total })}>
          <Rows rows={byRoute(records, t("unnamed"))} />
          {total > records.length && (
            <Quiet>{t("highwayMore", { shown: records.length, total })}</Quiet>
          )}
        </Group>
      )}
      {nearby.stores.length > 0 && <Stores pnu={pnu} around={nearby.stores} />}
    </Stack>
  );
}
