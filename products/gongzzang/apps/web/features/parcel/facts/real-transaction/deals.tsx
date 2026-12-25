/** @jsxImportSource @perfectory/ui */
"use client";

import { formatAreaM2, formatPrice } from "@perfectory/korean";
import { Stack } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import type { ComponentProps } from "react";
import { Dated, Quiet, UNSAID } from "../../fact";
import { dayLabel } from "../../provider-values";
import {
  accuracyPercent,
  CANDIDATE_TIER,
  type Comparable,
  coverageGroups,
  type Deal,
  industrialRegion,
  isInferred,
  LINKED_TIER,
  lotOfPnu,
  type RealTransaction,
  UNMEASURED,
} from "./real-transaction";

type T = ReturnType<typeof useTranslations<"parcel.realTransaction">>;
type Row = ComponentProps<typeof Dated>["of"][number];

// The provider's name of each area column (rt.molit.go.kr 조건별 자료제공 headers), by the kind the document says it is.
// 전용/연면적 is one column of the 공장창고 and 상업업무용 files. A kind this list lacks is the bare 면적.
const BUILDING_AREA: Record<string, string> = {
  exclusive: "exclusiveArea",
  total_floor: "totalFloorArea",
  exclusive_or_total_floor: "exclusiveOrTotalFloorArea",
  contract: "contractArea",
};
const LAND_AREA: Record<string, string> = {
  plottage: "plottage",
  land_right: "landRightArea",
  deal: "contractArea",
};

/** The parcel's own deals, newest contract first; a cancelled one stays and says so. */
export function OwnDeals({ data, only }: { data: RealTransaction; only?: number }) {
  const t = useTranslations("parcel.realTransaction");
  const shown = data.transactions.slice(0, only);
  const all = only === undefined;
  return (
    <Stack gap="16">
      <Dated of={shown.map((deal) => dealRow(t, deal))} />
      {shown.some((deal) => deal.place_tier === CANDIDATE_TIER) && (
        <Quiet>{t("candidateNote")}</Quiet>
      )}
      {all && data.transactions_omitted > 0 && (
        <Quiet>{t("omitted", { count: data.transactions_omitted })}</Quiet>
      )}
    </Stack>
  );
}

/** The newest 공장창고 deals of the parcel's 법정동, masked lots as the provider writes them. */
export function NearDeals({ data, only }: { data: RealTransaction; only?: number }) {
  const t = useTranslations("parcel.realTransaction");
  return <Dated of={data.comparables.slice(0, only).map((deal) => comparableRow(t, deal))} />;
}

/** The middle price of the 법정동's factories and warehouses, or null when the document has none. */
export function useMedianWords(): (data: RealTransaction) => string | null {
  const t = useTranslations("parcel.realTransaction");
  return (data) => {
    const region = industrialRegion(data);
    const median = region?.land_price_per_m2_10k_krw?.median;
    return region && median != null
      ? t("median", { price: formatPrice(Math.round(median) * 10_000), count: region.deal_count })
      : null;
  };
}

/** From when each category not held whole yet is held: "<categories> YYYY-MM 이후". */
export function Coverage({ data }: { data: RealTransaction }) {
  const t = useTranslations("parcel.realTransaction");
  const groups = coverageGroups(data);
  if (groups.length === 0) return null;
  return (
    <Stack gap="4">
      {groups.map(({ fromMonth, datasets }) => {
        const names = datasets.map((slug) => t(`datasets.${slug}`)).join(", ");
        return (
          <Quiet key={fromMonth ?? "none"}>
            {fromMonth === null
              ? t("coverageNone", { datasets: names })
              : t("coverage", { datasets: names, month: dayLabel(fromMonth) })}
          </Quiet>
        );
      })}
    </Stack>
  );
}

/**
 * A scored masked lot says its tier and the accuracy its band measured: 추정 · 정확도 N% when linked,
 * 후보 · 정확도 N% when this parcel is one of its candidates, 후보 · 정확도 미측정 when its band is
 * unmeasured; any other inferred link says 추정.
 */
function inferredMark(t: T, deal: Deal | Comparable): string | null {
  const percent = accuracyPercent(deal.place_accuracy);
  if (deal.place_tier === CANDIDATE_TIER) {
    if (deal.place_accuracy_state === UNMEASURED) return t("candidateUnmeasured");
    return percent == null ? t("candidate") : t("candidateAccuracy", { percent });
  }
  if (deal.place_tier === LINKED_TIER && percent != null) return t("inferredAccuracy", { percent });
  return isInferred(deal.place_identity_grade) ? t("inferred") : null;
}

const marksOf = (marks: (string | null | undefined | false)[]) =>
  marks.filter((mark): mark is string => Boolean(mark));

function priceOf(t: T, deal: Deal): string {
  // The provider writes 전세 as a rent of 0.
  if (deal.monthly_rent_10k_krw === 0 && deal.deposit_10k_krw != null)
    return t("jeonse", { price: formatPrice(deal.deposit_10k_krw * 10_000) });
  const price = [
    deal.deal_amount_10k_krw != null && formatPrice(deal.deal_amount_10k_krw * 10_000),
    deal.deposit_10k_krw != null &&
      t("deposit", { price: formatPrice(deal.deposit_10k_krw * 10_000) }),
    deal.monthly_rent_10k_krw != null &&
      t("rent", { price: formatPrice(deal.monthly_rent_10k_krw * 10_000) }),
  ];
  return price.filter(Boolean).join(" · ") || UNSAID;
}

function dealRow(t: T, deal: Deal): Row {
  const lots = deal.place_lots ?? [];
  const building = BUILDING_AREA[deal.building_area_kind ?? ""] ?? "area";
  const land = LAND_AREA[deal.land_area_kind ?? ""] ?? "landArea";
  return {
    day: deal.deal_date ?? UNSAID,
    value: priceOf(t, deal),
    notes: [
      t(`datasets.${deal.dataset_slug}`),
      deal.building_area_m2 != null &&
        `${t(`fields.${building}`)} ${formatAreaM2(deal.building_area_m2)}`,
      deal.land_area_m2 != null && `${t(`fields.${land}`)} ${formatAreaM2(deal.land_area_m2)}`,
      deal.floor && t("floor", { floor: deal.floor }),
      deal.build_year != null && t("buildYear", { year: deal.build_year }),
      deal.land_use,
    ],
    marks: marksOf([
      deal.cancelled && t("cancelled", { date: dayLabel(deal.cancel_date ?? "") }).trim(),
      // The provider's own word (지분구분): with it the areas are the share's.
      deal.share_dealing_type,
      inferredMark(t, deal),
      lots.length > 1 && t("bundleLots", { lots: lots.map(lotOfPnu).join(", ") }),
    ]),
  };
}

function comparableRow(t: T, deal: Comparable): Row {
  return {
    day: deal.deal_date ?? UNSAID,
    value:
      deal.deal_amount_10k_krw == null ? UNSAID : formatPrice(deal.deal_amount_10k_krw * 10_000),
    notes: [
      deal.jibun_raw && t("lot", { jibun: deal.jibun_raw }),
      deal.land_area_m2 != null && `${t("fields.plottage")} ${formatAreaM2(deal.land_area_m2)}`,
      deal.building_area_m2 != null && `${t("fields.area")} ${formatAreaM2(deal.building_area_m2)}`,
      deal.land_use,
    ],
    marks: marksOf([inferredMark(t, deal)]),
  };
}
