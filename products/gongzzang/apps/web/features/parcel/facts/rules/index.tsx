"use client";

import { useTranslations } from "next-intl";
import { useState } from "react";
import type { ParcelDocument, Regulation } from "@/lib/api/parcels";
import { regulationsInOrder } from "@/lib/parcels/regulations";
import { Group, type ParcelFact, useSource } from "../../fact";
import text from "./ko.json";

export const rules: ParcelFact<null> = {
  id: "rules",
  text,
  // Everything it shows is in the parcel's own document.
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "rules", pnu],
    queryFn: async () => null,
    staleTime: Number.POSITIVE_INFINITY,
  }),
  sections(_answer, { data }) {
    if ((data.zonings?.length ?? 0) === 0 && data.regulations === undefined) return [];
    return [{ id: "rules", label: text.name, content: <RulesSection data={data} /> }];
  },
};

function RulesSection({ data }: { data: ParcelDocument }) {
  const t = useTranslations("parcel.rules");
  const source = useSource(data.through)(t("source"), "land_use_plan");
  const zonings = data.zonings ?? [];
  return (
    <div>
      {zonings.length > 0 && (
        <Group title={t("zoning")} note={source}>
          <ul className="flex flex-col gap-1.5 text-body-sm">
            {zonings.map((zone) => (
              <li key={zone.zone_code} className="flex items-center justify-between gap-2">
                <span className="text-ink">{zone.zone_name}</span>
                {(zone.inclusion_code === "1" || zone.inclusion_code === "2") && (
                  <Mark>{zone.inclusion_code === "1" ? t("included") : t("conflicting")}</Mark>
                )}
              </li>
            ))}
          </ul>
        </Group>
      )}
      <Group title={t("others")} note={zonings.length > 0 ? undefined : source}>
        <Regulations regulations={data.regulations} />
      </Group>
    </div>
  );
}

/** 토지이용계획 of the parcel beyond its 용도지역, in the source's names: not carried yet, not received, none, or every line of it. */
function Regulations({ regulations }: { regulations: Regulation[] | null | undefined }) {
  const t = useTranslations("parcel.rules");
  const [open, setOpen] = useState(false);
  // A document baked before it carried them: no word on the parcel, only that they are still to come.
  if (regulations === undefined) return <Quiet>{t("beingPrepared")}</Quiet>;
  if (regulations === null) return <Quiet>{t("notReceived")}</Quiet>;
  if (regulations.length === 0) return <Quiet>{t("onlyZoning")}</Quiet>;
  const { first, more } = regulationsInOrder(regulations);
  return (
    <>
      <ul className="flex flex-col gap-1.5 text-body-sm">
        {(open ? [...first, ...more] : first).map((one) => (
          <li
            key={`${one.zone_code} ${one.inclusion_code} ${one.remark}`}
            className="flex items-start justify-between gap-2"
          >
            <span className="flex flex-col">
              <span className="text-ink">
                {one.zone_name || t("unnamed", { code: one.zone_code })}
              </span>
              {one.remark && <span className="text-caption text-muted">{one.remark}</span>}
            </span>
            {one.inclusion_code === "2" && <Mark>{t("conflicting")}</Mark>}
            {one.inclusion_code === "3" && <Mark>{t("adjoining")}</Mark>}
          </li>
        ))}
      </ul>
      {!open && more.length > 0 && (
        <button
          type="button"
          className="self-start text-body-sm text-primary-active"
          onClick={() => setOpen(true)}
        >
          {t("more", { count: more.length })}
        </button>
      )}
    </>
  );
}

function Mark({ children }: { children: string }) {
  return (
    <span className="shrink-0 rounded border border-hairline px-1.5 text-caption text-muted">
      {children}
    </span>
  );
}

function Quiet({ children }: { children: string }) {
  return <p className="text-body-sm text-muted">{children}</p>;
}
