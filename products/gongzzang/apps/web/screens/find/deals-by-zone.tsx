/** @jsxImportSource @perfectory/ui */
"use client";

import { type ChartPick, LineChart, List, ListRow, Stack, Text } from "@perfectory/ui";
import { useState } from "react";
import { Quiet } from "@/features/parcel/fact";
import { dayLabel } from "@/features/parcel/provider-values";
import { OPENED, placeOf } from "@/lib/deals/per-area";
import findDealsWords from "@/lib/i18n/messages/find-deals.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { formatPricePerPyeong } from "@/lib/listings/format";
import type { TownDeals, ZoneGroup } from "@/lib/search/data-api";

const useTranslations = translationsFrom(findDealsWords);

/** 용도지역을 모두 볼 때. 공업지역과 녹지는 값이 열 배쯤 달라, 섞은 값 대신 거래 수와 묶음마다의 값을 보인다. */
export function DealsByZone({
  town: { years, zones, inside },
  onZone,
}: {
  readonly town: TownDeals;
  readonly onZone: (zone: ZoneGroup) => void;
}): React.ReactElement | null {
  const t = useTranslations("find.dealsChart");
  const named = useTranslations("find.zones");
  const [picked, setPicked] = useState<ChartPick>();
  const [first, last] = [years[0], years.at(-1)];
  if (!first || !last) return null;
  const say = (at: number) =>
    t("yearCount", { year: at, count: years.find(({ year }) => year === at)?.deal_count ?? 0 });
  return (
    <Stack gap="24">
      <Stack gap="16">
        <Text as="p" typography="body-small" color="secondary">
          {say(picked && "at" in picked ? picked.at : last.year)}
        </Text>
        <LineChart
          label={t("yearly")}
          from={Math.min(OPENED, first.year)}
          to={last.year}
          line={{ name: t("middle", { place: placeOf({ inside }) }), of: [] }}
          bars={{
            name: t("count"),
            of: years.map(({ year, deal_count }) => ({ at: year, value: deal_count })),
          }}
          picked={picked}
          onPick={setPicked}
          say={say}
          tick={String}
        />
      </Stack>
      {/* 단지 안의 것은 묶음마다의 값이 없어, 하나를 고르라고만 해요. */}
      {inside && <Quiet>{t("differ")}</Quiet>}
      {zones.groups.length > 0 && (
        <Stack gap="8">
          <Text as="h3" typography="body" strong>
            {t("byZone")}
          </Text>
          <Quiet>{t("differ")}</Quiet>
          <Quiet>{t("zoneFrom", { from: dayLabel(zones.from), to: dayLabel(zones.to) })}</Quiet>
          <List>
            {zones.groups.map(({ zone, deal_count, whole_price: price }) => (
              <ListRow
                key={zone}
                title={named(zone)}
                note={
                  price.median_10k_krw_per_m2 == null
                    ? t("fewOf", {
                        all: deal_count,
                        left: deal_count - price.deal_count,
                        count: price.deal_count,
                      })
                    : t("perPyeong", {
                        price: formatPricePerPyeong(price.median_10k_krw_per_m2 * 10_000),
                      })
                }
                side={t("times", { count: deal_count })}
                onPress={() => onZone(zone)}
              />
            ))}
          </List>
        </Stack>
      )}
    </Stack>
  );
}
