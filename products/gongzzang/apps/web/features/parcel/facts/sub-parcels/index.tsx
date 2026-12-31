/** @jsxImportSource @perfectory/ui */
"use client";

import { List, ListRow, Stack } from "@perfectory/ui";
import { translationsFrom } from "@/lib/i18n/translations";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Group, type ParcelFact, Quiet } from "../../fact";
import text from "./ko.json";
import { fetchSubParcels, jibunLabel, type SubParcelLink, type SubParcels } from "./sub-parcels";

const useTranslations = translationsFrom({ parcel: { subParcels: text } });

export const subParcels: ParcelFact<SubParcels | null, "subParcels"> = {
  id: "subParcels",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "sub-parcels", pnu],
    queryFn: ({ signal }) => fetchSubParcels(pnu, signal),
    // The 부속지번 file is published monthly.
    staleTime: 60 * 60_000,
  }),
  fold: {
    under: "building",
    say: (answer) =>
      answer && answer.on_other_total + answer.from_other_total > 0
        ? { summary: null, content: <SubParcelsSection links={answer} /> }
        : null,
  },
};

/**
 * 부속지번 from the 부속지번 lane, both ways: the other parcels a register on this 대지
 * also stands on, and the registers on another 대지 that also stand here. Each names the register's
 * 대장종류 and the other parcel's 지번, and opens that parcel when Foundation knows its PNU.
 */
function SubParcelsSection({ links }: { links: SubParcels }) {
  const t = useTranslations("parcel.subParcels");
  const { push } = usePanelStack();
  const list = (entries: SubParcelLink[], total: number) => (
    <Stack gap="8">
      <List>
        {entries.map(({ mgmt_key, other_pnu, other_jibun, register_kind_name }) => {
          const title = [jibunLabel(other_jibun), register_kind_name].filter(Boolean).join(" · ");
          const key = [mgmt_key, other_pnu, other_jibun].join("|");
          return other_pnu ? (
            <ListRow
              key={key}
              title={title}
              onPress={() => push({ kind: "parcel", id: other_pnu, view: "summary" })}
            />
          ) : (
            <ListRow key={key} title={title} />
          );
        })}
      </List>
      {total > entries.length && <Quiet>{t("more", { shown: entries.length, total })}</Quiet>}
    </Stack>
  );
  return (
    <Stack gap="24">
      {links.on_other_total > 0 && (
        <Group title={t("onOther", { count: links.on_other_total })} note={t("source")}>
          {list(links.on_other_parcels, links.on_other_total)}
        </Group>
      )}
      {links.from_other_total > 0 && (
        <Group title={t("fromOther", { count: links.from_other_total })} note={t("source")}>
          {list(links.from_other_parcels, links.from_other_total)}
        </Group>
      )}
    </Stack>
  );
}
