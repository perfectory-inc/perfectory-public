/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPrice, formatSourceDay } from "@perfectory/korean";
import { Accordion, PanelSection, PressCard, Stack, Text } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { Dated, UNSAID } from "@/features/parcel/fact";
import { useReceivedWords, useWaitWords } from "@/features/parcel/sale-words";
import {
  type CourtResult,
  courtSales,
  ofAppraisal,
  onbidSales,
  type Sale,
} from "@/features/parcel/sales";
import { useSome } from "@/features/parcel/use-some";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { nameOf, type Parcel, saidOf } from "@/lib/parcels/parcel";

/** 이 땅의 경매와 공매, 그리고 지난 경매의 결과. 아무것도 없으면 이 묶음도 없어요. */
export function Sales({ parcel }: { readonly parcel: Parcel }): React.ReactElement | null {
  const sales: Sale[] = [...courtSales(parcel), ...onbidSales(parcel)];
  const ended = saidOf(parcel, "court_auction");
  if (sales.length + (ended?.sale_results.length ?? 0) === 0) return null;
  return (
    <Listed
      parcel={parcel}
      sales={sales}
      results={ended?.sale_results ?? []}
      total={ended?.sale_result_total ?? 0}
    />
  );
}

function Listed({
  parcel,
  sales,
  results,
  total,
}: Pick<Parameters<typeof Ended>[0], "results" | "total"> & {
  readonly parcel: Parcel;
  readonly sales: readonly Sale[];
}) {
  const t = useTranslations("find.sale");
  const received = useReceivedWords(parcel);
  const { push } = usePanelStack();
  const { some, more } = useSome(sales);
  // 둘 가운데 하나를 지금 내지 않으면 나머지만 세지 않아요.
  const { court_auction: court, public_auction: onbid } = parcel.sections;
  const known = [court, onbid].every((section) => section?.state !== "withheld");
  const counted = known && sales.length > 0;
  const ways = (["court", "onbid"] as const).filter((way) => sales.some((one) => one.way === way));
  return (
    <PanelSection title={counted ? t("count", { count: sales.length }) : t("name")}>
      <Stack gap="12">
        {sales.length > 0 && (
          <Stack gap="24">
            {some.map((sale) => (
              <SaleRow
                key={sale.of}
                sale={sale}
                onOpen={() =>
                  push({ kind: "sale", id: `${nameOf(parcel)}-${sale.of}`, view: "summary" })
                }
              />
            ))}
          </Stack>
        )}
        {more}
        {ways.map((way) => (
          <Text key={way} as="p" typography="caption" color="tertiary">
            {received(way)}
          </Text>
        ))}
        {results.length > 0 && <Ended results={results} total={total} />}
      </Stack>
    </PanelSection>
  );
}

function SaleRow({ sale, onOpen }: { readonly sale: Sale; readonly onOpen: () => void }) {
  const t = useTranslations("find.sale");
  const waits = useWaitWords();
  const { way, number, minimum, failed, day, wait } = sale;
  const price = minimum === null ? t("minimumUnsaid") : t("least", { price: formatPrice(minimum) });
  const share = ofAppraisal(sale);
  return (
    <PressCard flat label={[t(`way.${way}`), price, waits(wait)].join(", ")} onPress={onOpen}>
      <Stack gap="4">
        <Stack row between gap="8">
          <Text typography="caption" color="secondary">
            {[t(`way.${way}`), number].filter(Boolean).join(" · ")}
          </Text>
          <Text typography="caption" color={wait ? "brand" : "tertiary"} strong>
            {waits(wait)}
          </Text>
        </Stack>
        <Text typography="body" strong>
          {price}
        </Text>
        <Text typography="caption" color="tertiary">
          {[
            share !== null && t("ofAppraisal", { percent: share }),
            failed !== null && t("failed", { count: failed }),
            t(`day.${wait?.until ?? (way === "court" ? "sale" : "ends")}`, {
              day: formatSourceDay(day),
            }),
          ]
            .filter(Boolean)
            .join(" · ")}
        </Text>
      </Stack>
    </PressCard>
  );
}

function Ended({
  results,
  total,
}: {
  readonly results: readonly CourtResult[];
  /** 오래되어 싣지 않은 것까지 모두 몇 건인지. */
  readonly total: number;
}) {
  const t = useTranslations("find.sale");
  const { some, more } = useSome(results);
  const won = (key: "ended.sold" | "appraisal" | "least", price: number | null | undefined) =>
    !!price && t(key, { price: formatPrice(price) });
  return (
    <Accordion
      items={[
        {
          id: "ended",
          title: t("ended.title"),
          summary: t("ended.count", { count: total }),
          children: (
            <Stack gap="12">
              <Dated
                of={some.map((one) => ({
                  day: one.sale_date ?? UNSAID,
                  value: won("ended.sold", one.sale_amount_krw) || UNSAID,
                  notes: [
                    one.user_case_no ?? one.case_no,
                    one.building_name,
                    [one.court_name, one.department_name].filter(Boolean).join(" "),
                    won("appraisal", one.appraisal_amount_krw),
                    won("least", one.minimum_bid_price_krw),
                    !!one.failed_bid_count && t("failed", { count: one.failed_bid_count }),
                    one.print_address_raw,
                  ],
                }))}
              />
              {more}
            </Stack>
          ),
        },
      ]}
    />
  );
}
