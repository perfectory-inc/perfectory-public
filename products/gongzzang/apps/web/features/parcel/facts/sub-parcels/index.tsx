/** @jsxImportSource @perfectory/ui */
"use client";

import { List, ListRow, Stack } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { type BuildingSite, type Parcel, saidOf } from "@/lib/parcels/parcel";
import { Group, type ParcelFact, Quiet } from "../../fact";
import text from "./ko.json";

type Row = { readonly site: BuildingSite; readonly lot: BuildingSite["lots"][number] };

/** The other parcels the buildings of this one also stand on, and the parcel each building of another that reaches here is of. */
function bothWays(parcel: Parcel) {
  const sites = (saidOf(parcel, "building_sites") ?? []).map((site) => {
    const lot = site.lots.find(({ role }) => role === "site");
    return { site, lot, own: lot?.place_id === parcel.place_id };
  });
  const own = sites.filter((one) => one.own);
  return {
    onOther: {
      total: own.reduce((sum, { site }) => sum + site.lot_total - 1, 0),
      rows: own.flatMap(({ site }) =>
        site.lots.flatMap((lot): Row[] => (lot.role === "attached" ? [{ site, lot }] : [])),
      ),
    },
    fromOther: {
      total: sites.length - own.length,
      rows: sites.flatMap((one): Row[] =>
        one.own || !one.lot ? [] : [{ site: one.site, lot: one.lot }],
      ),
    },
  };
}

export const subParcels: ParcelFact<"subParcels"> = {
  id: "subParcels",
  text,
  fold: {
    under: "building",
    say: (parcel) =>
      saidOf(parcel, "building_sites")?.length
        ? { summary: null, content: <SubParcelsSection parcel={parcel} /> }
        : null,
  },
};

/** 부속지번 both ways. Each row names the register's 대장종류 and the other parcel's 지번, and opens that parcel while it is there. */
function SubParcelsSection({ parcel }: { parcel: Parcel }) {
  const t = useTranslations("parcel.subParcels");
  const { push } = usePanelStack();
  const { onOther, fromOther } = bothWays(parcel);
  const list = ({ rows, total }: typeof onOther) => (
    <Stack gap="8">
      <List>
        {rows.map(({ site: { register_pk, register_kind_name }, lot: { place_id, jibun } }) => {
          const title = [jibun, register_kind_name].filter(Boolean).join(" · ");
          const open = () => place_id && push({ kind: "parcel", id: place_id, view: "summary" });
          return (
            <ListRow
              key={[register_pk, place_id, jibun].join("|")}
              title={title}
              {...(place_id && { onPress: open })}
            />
          );
        })}
      </List>
      {total > rows.length && <Quiet>{t("more", { shown: rows.length, total })}</Quiet>}
    </Stack>
  );
  return (
    <Stack gap="24">
      {onOther.total > 0 && (
        <Group title={t("onOther", { count: onOther.total })} note={t("source")}>
          {list(onOther)}
        </Group>
      )}
      {fromOther.total > 0 && (
        <Group title={t("fromOther", { count: fromOther.total })} note={t("source")}>
          {list(fromOther)}
        </Group>
      )}
    </Stack>
  );
}
