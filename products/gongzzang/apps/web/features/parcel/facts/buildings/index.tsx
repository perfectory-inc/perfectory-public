/** @jsxImportSource @perfectory/ui */
"use client";

import { formatAreaM2 } from "@perfectory/korean";
import { List, ListRow, Stack } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import type { BuildingsResponse } from "@/lib/api/buildings";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useBuildingWords } from "../../building-words";
import { Group, type Parcel, type ParcelFact, Quiet, Rows } from "../../fact";
import { parcelBuildingsQuery } from "../../queries";
import text from "./ko.json";

const NOTHING: BuildingsResponse = { buildings: [], unlinked_units: [] };

/** Answered with none, not failed, under the number the parcel has now: a retired one has none. */
function hasNoBuilding({ pnu, place }: Parcel, answer: BuildingsResponse | undefined): boolean {
  if (!answer || place?.current_code !== pnu) return false;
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
      const area = all.reduce((sum, { total_area_m2 }) => sum + (total_area_m2 ?? 0), 0);
      const [only] = all.length === 1 ? all : [];
      return {
        summary: only
          ? [only.purpose, only.built_year && t("builtYear", { year: only.built_year })]
              .filter(Boolean)
              .join(" · ") || t("title", { count: 1 })
          : all.length > 1
            ? [
                t("title", { count: all.length }),
                area > 0 && t("areaSum", { area: formatAreaM2(area) }),
              ]
                .filter(Boolean)
                .join(" · ")
            : null,
        content: (
          <Stack gap="24">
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
