/** @jsxImportSource @perfectory/ui */
"use client";

import { formatNumber, formatSourceDay } from "@perfectory/korean";
import { Stack, Table } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { Group, type ParcelFact, Quiet, Rows, UNSAID } from "../../fact";
import { chronological, type Energy, fetchEnergy, gasConnection } from "./energy";
import text from "./ko.json";

/**
 * The parcel's monthly 전기·가스, and 인입 가능성: the public signals that city gas and a road reach it. A signal is
 * evidence, not a ruling: a parcel without one shows nothing, never "없음".
 */
export const energy: ParcelFact<Energy | null, "energy"> = {
  id: "energy",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "energy", pnu],
    queryFn: ({ signal }) => fetchEnergy(pnu, signal),
    // The lane changes when a month's 전기·가스 file lands, about monthly.
    staleTime: 60 * 60_000,
  }),
  fold: {
    under: "power",
    say(answer, { data }, t) {
      const used = answer && answer.months.length > 0 ? answer : null;
      const gas = gasConnection(answer);
      const road = data.characteristics?.road_contact ?? null;
      if (!used && !gas && !road) return null;
      return {
        summary: gas ? t("utility.gasSeen") : used ? t("title") : t("utility.title"),
        content: (
          <Stack gap="24">
            {used && <EnergySection energy={used} />}
            {(gas || road) && <UtilitySection gas={gas} road={road} />}
          </Stack>
        ),
      };
    },
  },
};

/**
 * 건물 에너지 from the 월별 전기·가스 lane: the 지번's newest twelve months, oldest
 * first, 전기 in the provider's kWh and 가스 as the source's 사용량 (no unit is stated). A month without a row of an
 * energy is "-", never 0. The
 * provider's own exclusions (산업·수송·발전 uses, houses) are said beside the numbers: a factory's
 * 산업용 meter is not in these files.
 */
function EnergySection({ energy }: { energy: Energy }) {
  const t = useTranslations("parcel.energy");
  const number = (value: number | null | undefined) =>
    value == null ? UNSAID : formatNumber(value, { maximumFractionDigits: 3 });
  return (
    <Group
      title={t("title")}
      note={
        energy.latest_use_ym
          ? t("source", { month: formatSourceDay(energy.latest_use_ym) })
          : t("sourceUndated")
      }
    >
      <Table
        label={t("title")}
        rows={chronological(energy)}
        rowKey={(month) => month.use_ym}
        columns={[
          {
            title: t("month"),
            rowHeader: true,
            nowrap: true,
            cell: (m) => formatSourceDay(m.use_ym),
          },
          {
            title: t("electricity", { unit: energy.electricity_unit }),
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

function UtilitySection({
  gas,
  road,
}: {
  gas: { latestUseYm: string } | null;
  road: string | null;
}) {
  const t = useTranslations("parcel.energy.utility");
  const rows: [string, ReactNode][] = [];
  if (gas) rows.push([t("gas"), t("gasUsed", { month: formatSourceDay(gas.latestUseYm) })]);
  if (road) rows.push([t("roadContact"), road]);
  return (
    <Group title={t("title")}>
      <Rows rows={rows} />
      <Quiet>{t("caveat")}</Quiet>
    </Group>
  );
}
