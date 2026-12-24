"use client";

import { useTranslations } from "next-intl";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Group, type ParcelFact } from "../../fact";
import text from "./ko.json";
import { fetchSubParcels, jibunLabel, type SubParcelLink, type SubParcels } from "./sub-parcels";

export const subParcels: ParcelFact<SubParcels | null> = {
  id: "subParcels",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "sub-parcels", pnu],
    queryFn: ({ signal }) => fetchSubParcels(pnu, signal),
    // The 부속지번 file is published monthly.
    staleTime: 60 * 60_000,
  }),
  sections(answer) {
    if (!(answer && answer.on_other_total + answer.from_other_total > 0)) return [];
    return [
      {
        id: "subParcels",
        label: text.name,
        content: <SubParcelsSection links={answer} />,
      },
    ];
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
    <ul className="flex flex-col gap-1.5">
      {entries.map((link) => (
        <li
          key={[link.mgmt_key, link.other_pnu, link.other_jibun].join("|")}
          className="flex items-center justify-between gap-2 text-body-sm"
        >
          <span className="text-ink">
            {[jibunLabel(link.other_jibun), link.register_kind_name].filter(Boolean).join(" · ")}
          </span>
          {link.other_pnu && (
            <button
              type="button"
              onClick={() =>
                push({ kind: "parcel", id: link.other_pnu as string, view: "summary" })
              }
              className="rounded-md border border-hairline px-2 py-0.5 text-caption hover:bg-surface-cream-strong"
            >
              {t("open")} ›
            </button>
          )}
        </li>
      ))}
      {total > entries.length && (
        <li className="text-caption text-muted">{t("more", { shown: entries.length, total })}</li>
      )}
    </ul>
  );
  return (
    <div>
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
    </div>
  );
}
