/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPrice } from "@perfectory/korean";
import { Accordion, PanelSection, PressCard, Stack, Text } from "@perfectory/ui";
import { Dated, UNSAID } from "@/features/parcel/fact";
import type {
  CourtAuction,
  CourtAuctionSaleResult,
} from "@/features/parcel/facts/court-auction/court-auction";
import type { PublicAuctions } from "@/features/parcel/facts/public-auction/public-auction";
import { dayLabel } from "@/features/parcel/provider-values";
import { useReceivedWords, useWaitWords } from "@/features/parcel/sale-words";
import { courtSales, ofAppraisal, onbidSales, type Sale } from "@/features/parcel/sales";
import { useSome } from "@/features/parcel/use-some";
import findSaleWords from "@/lib/i18n/messages/find-sale.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { usePanelStack } from "@/lib/panel/use-panel-stack";

const useTranslations = translationsFrom(findSaleWords);

/** 이 땅의 경매와 공매, 그리고 지난 경매의 결과. 아무것도 없으면 이 묶음도 없어요. */
export function Sales({
  pnu,
  court,
  onbid,
}: {
  readonly pnu: string;
  readonly court: CourtAuction | null;
  readonly onbid: PublicAuctions | undefined;
}): React.ReactElement | null {
  const t = useTranslations("find.sale");
  const received = useReceivedWords();
  const { push } = usePanelStack();
  const sales: Sale[] = [...courtSales(pnu, court), ...onbidSales(pnu, onbid)];
  const { some, more } = useSome(sales);
  const results = court?.sale_results ?? [];
  if (sales.length + results.length === 0) return null;
  const days = {
    court: court?.receivedOn,
    onbid: onbid?.receivedOn,
  };
  const ways = (["court", "onbid"] as const).filter((way) => sales.some((one) => one.way === way));
  return (
    <PanelSection title={sales.length > 0 ? t("count", { count: sales.length }) : t("name")}>
      <Stack gap="12">
        {sales.length > 0 && (
          <Stack gap="24">
            {some.map((sale) => (
              <SaleRow
                key={sale.id}
                sale={sale}
                onOpen={() => push({ kind: "sale", id: sale.id, view: "summary" })}
              />
            ))}
          </Stack>
        )}
        {more}
        {ways.map((way) => (
          <Text key={way} as="p" typography="caption" color="tertiary">
            {received(way, days[way])}
          </Text>
        ))}
        {results.length > 0 && <Ended results={results} />}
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
            t(`day.${wait?.until ?? (way === "court" ? "sale" : "ends")}`, { day: dayLabel(day) }),
          ]
            .filter(Boolean)
            .join(" · ")}
        </Text>
      </Stack>
    </PressCard>
  );
}

function Ended({ results }: { readonly results: readonly CourtAuctionSaleResult[] }) {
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
          summary: t("ended.count", { count: results.length }),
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
