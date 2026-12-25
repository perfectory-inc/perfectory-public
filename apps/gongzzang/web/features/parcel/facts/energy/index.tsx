"use client";

import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { Group, type ParcelFact, Rows, type Section, UNSAID } from "../../fact";
import {
  chronological,
  type Energy,
  electricityPeak,
  fetchEnergy,
  gasConnection,
  monthLabel,
} from "./energy";
import text from "./ko.json";

/**
 * The parcel's monthly 전기·가스, and 인입 가능성: the public signals that city gas and a road reach it. A signal is
 * evidence, not a ruling: a parcel without one shows nothing, never "없음".
 */
export const energy: ParcelFact<Energy | null> = {
  id: "energy",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "energy", pnu],
    queryFn: ({ signal }) => fetchEnergy(pnu, signal),
    // The lane changes when a month's 전기·가스 file lands, about monthly.
    staleTime: 60 * 60_000,
  }),
  sections(answer, { data }) {
    const sections: Section[] = [];
    if (answer && answer.months.length > 0) {
      const content = <EnergySection energy={answer} />;
      sections.push({ id: "energy", label: text.name, content });
    }
    const gas = gasConnection(answer);
    const road = data.characteristics?.road_contact ?? null;
    if (gas || road) {
      const content = <UtilitySection gas={gas} road={road} />;
      sections.push({ id: "utility", label: text.utility.title, content });
    }
    return sections;
  },
};

/**
 * 건물 에너지 from the 월별 전기·가스 lane: the 지번's newest twelve months, oldest
 * first, 전기 in the provider's kWh with a bar against the window's largest month and 가스 as the
 * source's 사용량 (no unit is stated). A month without a row of an energy is "-", never 0. The
 * provider's own exclusions (산업·수송·발전 uses, houses) are said beside the numbers: a factory's
 * 산업용 meter is not in these files.
 */
function EnergySection({ energy }: { energy: Energy }) {
  const t = useTranslations("parcel.energy");
  const peak = electricityPeak(energy);
  const number = (value: number | null | undefined) =>
    value == null ? UNSAID : value.toLocaleString("ko-KR", { maximumFractionDigits: 3 });
  return (
    <Group
      title={t("title")}
      note={
        energy.latest_use_ym
          ? t("source", { month: monthLabel(energy.latest_use_ym) })
          : t("sourceUndated")
      }
    >
      <table className="w-full text-body-sm tabular-nums">
        <thead className="text-muted">
          <tr>
            <th scope="col" className="text-left font-normal">
              {t("month")}
            </th>
            <th scope="col" className="text-right font-normal">
              {t("electricity", { unit: energy.electricity_unit })}
            </th>
            <th scope="col" className="text-right font-normal">
              {t("gas")}
            </th>
          </tr>
        </thead>
        <tbody>
          {chronological(energy).map((month) => (
            <tr key={month.use_ym}>
              <th scope="row" className="text-left font-normal text-muted">
                {monthLabel(month.use_ym)}
              </th>
              <td className="text-right text-ink">
                <span className="inline-flex items-center justify-end gap-2">
                  {peak > 0 && month.electricity_usage != null && (
                    <span
                      aria-hidden="true"
                      className="inline-block h-1.5 rounded-sm bg-ink opacity-40"
                      style={{ width: `${Math.max(2, (month.electricity_usage / peak) * 48)}px` }}
                    />
                  )}
                  {number(month.electricity_usage)}
                </span>
              </td>
              <td className="text-right text-ink">{number(month.gas_usage)}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="text-caption text-muted">{t("exclusions")}</p>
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
  if (gas) rows.push([t("gas"), t("gasUsed", { month: monthLabel(gas.latestUseYm) })]);
  if (road) rows.push([t("roadContact"), road]);
  return (
    <Group title={t("title")}>
      <Rows rows={rows} />
      <p className="text-caption text-muted">{t("caveat")}</p>
    </Group>
  );
}
