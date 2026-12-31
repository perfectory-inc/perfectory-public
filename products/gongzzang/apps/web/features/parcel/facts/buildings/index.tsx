/** @jsxImportSource @perfectory/ui */
"use client";

import { formatArea, formatAreaM2 } from "@perfectory/korean";
import { List, ListRow, Stack } from "@perfectory/ui";
import type { BuildingsResponse } from "@/lib/api/buildings";
import { translationsFrom } from "@/lib/i18n/translations";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useBuildingWords } from "../../building-words";
import { Group, type Parcel, type ParcelFact, Quiet, Rows } from "../../fact";
import { parcelBuildingsQuery } from "../../queries";
import text from "./ko.json";

const useTranslations = translationsFrom({ parcel: { buildings: text } });

const NOTHING: BuildingsResponse = { buildings: [], unlinked_units: [] };

/** Answered with none, not failed, of a parcel standing now: one that ended has none either. */
function hasNoBuilding({ place }: Parcel, answer: BuildingsResponse | undefined): boolean {
  if (!answer || !place?.current_code) return false;
  return answer.buildings.length + answer.unlinked_units.length === 0;
}

export const buildings: ParcelFact<BuildingsResponse, "buildings"> = {
  id: "buildings",
  text,
  query: parcelBuildingsQuery,
  fold: {
    under: "building",
    say(answer, parcel, t) {
      const { buildings: all, unlinked_units: loose } = answer ?? NOTHING;
      const rights = parcel.data.land_right_total ?? 0;
      if (hasNoBuilding(parcel, answer) && rights === 0) {
        return { summary: t("list.none"), content: <Quiet>{t("list.noneMore")}</Quiet> };
      }
      if (all.length + loose.length + rights === 0) return null;
      const [only] = all.length === 1 ? all : [];
      return {
        summary: only
          ? [only.purpose, only.built_year && t("builtYear", { year: only.built_year })]
              .filter(Boolean)
              .join(" · ") || t("title", { count: 1 })
          : all.length > 1
            ? [
                t("title", { count: all.length }),
                parcel.floorArea && t("areaSum", { area: formatAreaM2(parcel.floorArea) }),
              ]
                .filter(Boolean)
                .join(" · ")
            : null,
        content: (
          <Stack gap="24">
            {answer?.site && <Site of={answer.site} />}
            {all.length + loose.length > 0 && (
              <BuildingRows pnu={parcel.pnu} all={all} loose={loose.length} />
            )}
            {rights > 0 && (
              <Group title={t("landRights")} note={t("landRightsSource")}>
                <Rows rows={[[t("landRights"), t("landRightCount", { count: rights })]]} />
              </Group>
            )}
          </Stack>
        ),
        open: all.length > 1,
      };
    },
  },
};

const percent = (ratio: number) =>
  `${ratio.toLocaleString("ko-KR", { maximumFractionDigits: 2 })}%`;

/** What the register says of all that stands on the parcel together: only what it says. */
function Site({ of }: { of: NonNullable<BuildingsResponse["site"]> }) {
  const t = useTranslations("parcel.buildings.site");
  const rows: [string, string | null | undefined | 0][] = [
    [t("floorArea"), of.floor_area_m2 && formatArea(of.floor_area_m2)],
    [t("parking"), of.parking_count && t("cars", { count: of.parking_count })],
    [t("coverage"), of.building_coverage_ratio && percent(of.building_coverage_ratio)],
    [t("ratio"), of.floor_area_ratio && percent(of.floor_area_ratio)],
  ];
  const said = rows.filter(([, value]) => value);
  if (said.length === 0) return null;
  return (
    <Group title={t("title")}>
      <Rows rows={said} />
    </Group>
  );
}

/** Each building in the register, and its units that no building holds; one opens its own panel. */
function BuildingRows({
  pnu,
  all,
  loose,
}: {
  pnu: string;
  all: BuildingsResponse["buildings"];
  loose: number;
}) {
  const t = useTranslations("parcel.buildings");
  const words = useBuildingWords();
  const { push } = usePanelStack();
  const open = (id: string) => () =>
    push({ kind: "building", id: `${pnu}-${id}`, view: "summary" });
  return (
    <List>
      {all.map((building) => {
        const { name, facts } = words(building);
        const units = building.units.length;
        const note = [...facts, units > 0 && t("unitCount", { count: units })];
        return (
          <ListRow
            key={building.id}
            title={name}
            note={note.filter(Boolean).join(" · ")}
            onPress={open(building.id)}
          />
        );
      })}
      {loose > 0 && (
        <ListRow
          title={t("loose", { count: loose })}
          note={t("looseWhy")}
          onPress={open("loose")}
        />
      )}
    </List>
  );
}
