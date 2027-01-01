/** @jsxImportSource @perfectory/ui */
"use client";

import { formatArea, formatAreaM2, formatNumber } from "@perfectory/korean";
import { List, ListRow, Stack } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { type Buildings, isAnswered, nameOf, saidOf } from "@/lib/parcels/parcel";
import { useBuildingWords } from "../../building-words";
import { Group, type ParcelFact, Quiet, Rows } from "../../fact";
import { ofSite } from "../../site";
import text from "./ko.json";

export const buildings: ParcelFact<"buildings"> = {
  id: "buildings",
  text,
  fold: {
    under: "building",
    say(parcel, t) {
      const said = saidOf(parcel, "buildings");
      const all = said?.buildings ?? [];
      const loose = said?.unlinked_unit_count ?? 0;
      const rights = saidOf(parcel, "land_rights")?.total ?? 0;
      if (all.length + loose + rights === 0) {
        return isAnswered(parcel, "buildings")
          ? { summary: t("list.none"), content: <Quiet>{t("list.noneMore")}</Quiet> }
          : null;
      }
      return {
        summary: gistOf(all, ofSite(parcel, "floor_area_m2"), t),
        content: (
          <Stack gap="24">
            {said?.site && <Site of={said.site} />}
            {all.length + loose > 0 && (
              <BuildingRows parcel={nameOf(parcel)} all={all} loose={loose} />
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

type Say = Parameters<NonNullable<(typeof buildings)["fold"]>["say"]>[1];

/** The only building by its purpose and year, or how many there are and their area together. */
function gistOf([only, ...others]: Buildings["buildings"], area: number | undefined, t: Say) {
  if (!only) return null;
  const count = others.length + 1;
  const said =
    count === 1
      ? [only.purpose_name, only.built_year && t("builtYear", { year: only.built_year })]
      : [t("title", { count }), area && t("areaSum", { area: formatAreaM2(area) })];
  return said.filter(Boolean).join(" · ") || t("title", { count });
}

const percent = (ratio: number) => `${formatNumber(ratio, { maximumFractionDigits: 2 })}%`;

/** What the register says of all that stands on the parcel together: only what it says. */
function Site({ of }: { of: NonNullable<Buildings["site"]> }) {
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
  parcel,
  all,
  loose,
}: {
  parcel: string;
  all: Buildings["buildings"];
  loose: number;
}) {
  const t = useTranslations("parcel.buildings");
  const words = useBuildingWords();
  const { push } = usePanelStack();
  const open = (id: string) => () =>
    push({ kind: "building", id: `${parcel}-${id}`, view: "summary" });
  return (
    <List>
      {all.map((building) => {
        const { name, facts } = words(building);
        const units = building.unit_count;
        const note = [...facts, units > 0 && t("unitCount", { count: units })];
        return (
          <ListRow
            key={building.register_pk}
            title={name}
            note={note.filter(Boolean).join(" · ")}
            onPress={open(building.register_pk)}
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
