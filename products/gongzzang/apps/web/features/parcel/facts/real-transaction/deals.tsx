/** @jsxImportSource @perfectory/ui */
"use client";

import { formatAreaM2, formatPrice } from "@perfectory/korean";
import { Accordion, Stack } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import type { ComponentProps } from "react";
import { pricedOf } from "@/lib/deals/per-area";
import { useAgainst } from "@/lib/deals/use-against";
import { wordOf } from "@/lib/i18n/word-of";
import type { TownDeals } from "@/lib/search/data-api";
import { Dated, Quiet, UNSAID } from "../../fact";
import { dayLabel } from "../../provider-values";
import {
  accuracyPercent,
  type Deal,
  isInferred,
  isLandSale,
  isSettled,
  kindOf,
  lotOfPnu,
  type RealTransaction,
  splitDeals,
} from "./real-transaction";

type T = ReturnType<typeof useTranslations<"parcel.realTransaction">>;
type Row = ComponentProps<typeof Dated>["of"][number];

/** The deals settled on the parcel, newest contract first; a cancelled one stays and says so. */
export function OwnDeals({
  data,
  only,
  town,
}: {
  data: RealTransaction;
  only?: number;
  /** One kind of deal in its 법정동, once read: what its own of that kind are compared with. */
  town?: Pick<TownDeals, "kind" | "years"> | undefined;
}) {
  const t = useTranslations("parcel.realTransaction");
  const note = useTranslations("find.against");
  const compared = useAgainst(town);
  const shown = splitDeals(data).own.slice(0, only);
  const inferred = shown.filter((deal) => isInferred(deal.place_identity_grade));
  const all = only === undefined;
  const priceIn = (deal: Deal) => {
    const kind = kindOf(deal);
    return kind && compared(deal, kind);
  };
  return (
    <Stack gap="16">
      {town?.kind === "factory" &&
        shown.some((deal) => kindOf(deal) === "factory" && deal.land_area_m2) && (
          <Quiet>{note("note", { place: "town" })}</Quiet>
        )}
      <Dated
        of={shown.map((deal) => ({
          ...dealRow(t, deal),
          against: priceIn(deal),
        }))}
      />
      {inferred.length > 0 && <Quiet>{t("inferredNote")}</Quiet>}
      {inferred.some(isLandSale) && <Quiet>{t("landUnmeasured")}</Quiet>}
      {all && data.transactions_omitted > 0 && (
        <Quiet>{t("omitted", { count: data.transactions_omitted })}</Quiet>
      )}
    </Stack>
  );
}

/** The deals of a masked lot that may be this parcel's or another's, folded: none is counted as this parcel's. */
export function MaybeDeals({ data }: { data: RealTransaction }) {
  const t = useTranslations("parcel.realTransaction");
  const { maybe } = splitDeals(data);
  if (maybe.length === 0) return null;
  return (
    <Accordion
      items={[
        {
          id: "maybe",
          title: t("maybe", { count: maybe.length }),
          summary: t("maybeWhy"),
          children: (
            <Stack gap="16">
              <Dated
                of={maybe.map((deal) => {
                  const row = dealRow(t, deal);
                  // One candidate alone is still not sure to be the deal's, so its number says nothing.
                  const candidate = t("candidate", { count: deal.place_candidate_count ?? 1 });
                  return { ...row, marks: [candidate, ...(row.marks ?? [])] };
                })}
              />
              {maybe.some(isLandSale) && <Quiet>{t("landUnmeasured")}</Quiet>}
            </Stack>
          ),
        },
      ]}
    />
  );
}

/** A masked lot settled on this parcel says so with the accuracy its band measured: 위치 추정 · 정확도 N%. */
function inferredMark(t: T, deal: Deal): string {
  const percent = accuracyPercent(deal.place_accuracy);
  return percent == null ? t("inferred") : t("inferredAccuracy", { percent });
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
  const kind = kindOf(deal);
  return {
    day: deal.deal_date ?? UNSAID,
    value: priceOf(t, deal),
    notes: [
      wordOf(t, `datasets.${deal.dataset_slug}`),
      deal.land_area_m2 != null &&
        t("land", { kind: deal.land_area_kind ?? "", area: formatAreaM2(deal.land_area_m2) }),
      // A kind it does not tell, as 전용/연면적 of one column, is the building's.
      deal.building_area_m2 != null &&
        t("building", {
          kind: deal.building_area_kind ?? "",
          area: formatAreaM2(deal.building_area_m2),
        }),
      deal.floor && t("floor", { floor: deal.floor }),
      deal.build_year != null && t("buildYear", { year: deal.build_year }),
    ],
    marks: marksOf([
      deal.cancelled && t("cancelled", { date: dayLabel(deal.cancel_date ?? "") }).trim(),
      kind && pricedOf(deal, kind).sold === "unit" && t("unit"),
      // The provider's own word (지분구분): with it the areas are the share's.
      deal.share_dealing_type,
      isSettled(deal) && inferredMark(t, deal),
      lots.length > 1 && t("bundleLots", { lots: lots.map(lotOfPnu).join(", ") }),
    ]),
  };
}
