/** @jsxImportSource @perfectory/ui */
"use client";

import { formatAreaM2, formatPrice, formatSourceDay } from "@perfectory/korean";
import { Accordion, Stack } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import type { ComponentProps } from "react";
import { useAgainst } from "@/lib/deals/use-against";
import { wordOf } from "@/lib/i18n/word-of";
import { jibunOf } from "@/lib/parcels/address";
import type { TownDeals } from "@/lib/search/data-api";
import { Dated, Quiet, UNSAID } from "../../fact";
import {
  accuracyOf,
  type Deal,
  type Deals,
  isInferred,
  isLandSale,
  kindOf,
  splitDeals,
} from "./real-transaction";

type T = ReturnType<typeof useTranslations<"parcel.realTransaction">>;
type Row = ComponentProps<typeof Dated>["of"][number];

/** A deal as a row, in the panel's words. */
function useDealRow() {
  const t = useTranslations("parcel.realTransaction");
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  return (deal: Deal, placed: string | false) =>
    dealRow(t, (pnu) => jibunOf(pnu, mountain), deal, placed);
}

/** The deals settled on the parcel, newest contract first; a cancelled one stays and says so. */
export function OwnDeals({
  pnu,
  data,
  only,
  town,
}: {
  pnu: string;
  data: Deals;
  only?: number;
  /** One kind of deal in its 법정동, once read: what its own of that kind are compared with. */
  town?: Pick<TownDeals, "kind" | "years"> | undefined;
}) {
  const t = useTranslations("parcel.realTransaction");
  const say = useTranslations("find");
  const compared = useAgainst(town);
  const rowOf = useDealRow();
  const { own, omitted } = splitDeals(data);
  const shown = own.slice(0, only);
  const inferred = own.filter(isInferred);
  const all = only === undefined;
  const placed = (deal: Deal) => {
    if (!isInferred(deal)) return false;
    const percent = accuracyOf(deal, pnu);
    return [say("inferred"), percent !== undefined && t("accuracy", { percent })]
      .filter(Boolean)
      .join(" · ");
  };
  const priceIn = (deal: Deal) => {
    const kind = kindOf(deal);
    return kind && compared(deal, kind);
  };
  return (
    <Stack gap="16">
      {town?.kind === "factory" &&
        shown.some((deal) => kindOf(deal) === "factory" && deal.land_area_m2) && (
          <Quiet>{say("against.note", { place: "town" })}</Quiet>
        )}
      <Dated
        of={shown.map((deal) => ({
          ...rowOf(deal, placed(deal)),
          against: priceIn(deal),
        }))}
      />
      {inferred.length > 0 && <Quiet>{t("inferredNote")}</Quiet>}
      {shown.some((deal) => accuracyOf(deal, pnu)) && <Quiet>{t("accuracyNote")}</Quiet>}
      {inferred.some(isLandSale) && <Quiet>{t("landUnmeasured")}</Quiet>}
      {all && omitted > 0 && <Quiet>{t("omitted", { count: omitted })}</Quiet>}
    </Stack>
  );
}

/** The deals of a masked lot that may be this parcel's or another's, folded: none is counted as this parcel's. */
export function MaybeDeals({ data }: { data: Deals }) {
  const t = useTranslations("parcel.realTransaction");
  const rowOf = useDealRow();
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
                of={maybe.map((deal) =>
                  // One candidate alone is still not sure to be the deal's, so its number says nothing.
                  rowOf(deal, t("candidate", { count: deal.place_candidate_count ?? 1 })),
                )}
              />
              {maybe.some(isLandSale) && <Quiet>{t("landUnmeasured")}</Quiet>}
            </Stack>
          ),
        },
      ]}
    />
  );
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

/** `placed` says how it came to this parcel, when the provider did not write the whole lot. */
function dealRow(t: T, lotOf: (pnu: string) => string, deal: Deal, placed: string | false): Row {
  const lots = deal.place_lots ?? [];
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
      placed,
      deal.cancelled && t("cancelled", { date: formatSourceDay(deal.cancel_date ?? "") }).trim(),
      kindOf(deal) && deal.sold === "unit" && t("unit"),
      // The provider's own word (지분구분): with it the areas are the share's.
      deal.share_dealing_type,
      lots.length > 1 && t("bundleLots", { lots: lots.map(lotOf).join(", ") }),
    ]),
  };
}
