/** @jsxImportSource @perfectory/ui */
"use client";

import { formatNumber, formatSourceDay } from "@perfectory/korean";
import { Stack, Table } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { type SectionOf, saidOf } from "@/lib/parcels/parcel";
import { Group, type ParcelFact, Quiet, Rows, UNSAID } from "../../fact";
import text from "./ko.json";

/**
 * The parcel's monthly 전기·가스, and 인입 가능성: the public signals that city gas and a road reach it. A signal is
 * evidence, not a ruling: a parcel without one shows nothing, never "없음".
 */
export const energy: ParcelFact<"energy"> = {
  id: "energy",
  text,
  fold: {
    under: "power",
    say(parcel, t) {
      const said = saidOf(parcel, "energy");
      const used = said && said.months.length > 0;
      // No month with gas used says nothing about the pipe: the provider leaves out houses and 산업용 meters.
      const gas = said?.gas_last_used_month;
      const road = saidOf(parcel, "characteristics")?.road_contact;
      if (!used && !gas && !road) return null;
      return {
        summary: gas ? t("utility.gasSeen") : used ? t("title") : t("utility.title"),
        content: (
          <Stack gap="24">
            {used && <EnergySection months={said.months} />}
            {(gas || road) && <UtilitySection gas={gas} road={road} />}
          </Stack>
        ),
      };
    },
  },
};

/**
 * 건물 에너지 by month, oldest first: 가스 has no unit the source states, and a month without a row of an energy is "-",
 * never 0. The provider's own exclusions (산업·수송·발전 uses, houses) are said beside the numbers: a factory's
 * 산업용 meter is not in its files.
 */
function EnergySection({ months }: { months: SectionOf<"energy">["months"] }) {
  const t = useTranslations("parcel.energy");
  const number = (value: number | null | undefined) =>
    value == null ? UNSAID : formatNumber(value, { maximumFractionDigits: 3 });
  const [latest] = months;
  return (
    <Group
      title={t("title")}
      {...(latest && { note: t("source", { month: formatSourceDay(latest.use_ym) }) })}
    >
      <Table
        label={t("title")}
        rows={months.toReversed()}
        rowKey={(month) => month.use_ym}
        columns={[
          {
            title: t("month"),
            rowHeader: true,
            nowrap: true,
            cell: (m) => formatSourceDay(m.use_ym),
          },
          {
            title: t("electricity"),
            align: "end",
            cell: (m) => number(m.electricity_usage),
          },
          { title: t("gas"), align: "end", cell: (m) => number(m.gas_usage) },
        ]}
      />
      <Quiet>{t("exclusions")}</Quiet>
    </Group>
  );
}

type Signal = string | null | undefined;

/** `gas` is the last month it was used in. */
function UtilitySection({ gas, road }: { gas: Signal; road: Signal }) {
  const t = useTranslations("parcel.energy.utility");
  const rows: [string, ReactNode][] = [];
  if (gas) rows.push([t("gas"), t("gasUsed", { month: formatSourceDay(gas) })]);
  if (road) rows.push([t("roadContact"), road]);
  return (
    <Group title={t("title")}>
      <Rows rows={rows} />
      <Quiet>{t("caveat")}</Quiet>
    </Group>
  );
}
