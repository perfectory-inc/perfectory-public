/** @jsxImportSource @perfectory/ui */
"use client";

import { formatAreaM2, formatPrice } from "@perfectory/korean";
import { Button, PanelSection, Result, Skeleton, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { Dated } from "@/features/parcel/fact";
import { formatPricePerPyeong } from "@/lib/listings/format";
import { type FactoryDeals, fetchFactoryDeals } from "@/lib/search/data-api";
import { Trend } from "@/parts/trend";

/** 선에 그리는 해와, 처음에 보이는 거래. */
const [YEARS, DEALS] = [6, 3];

/** 단지가 걸친 동의 공장·창고 실거래. 머리의 땅값과 「실거래」가 같은 답을 봐요. */
export const useFactoryDeals = (ids: readonly string[]) =>
  useQuery({
    queryKey: ["panel", "complex", "deals", ids.join(",")],
    queryFn: ({ signal }) => fetchFactoryDeals(ids, signal),
    staleTime: 5 * 60_000,
  });

const pricedYears = ({ years }: FactoryDeals) =>
  years
    .slice(-YEARS)
    .flatMap(({ year, land_price_per_m2_10k_krw: price }) =>
      price == null ? [] : [{ year, value: price }],
    );
const say = (value: number) => formatPricePerPyeong(value * 10_000);

/** 가장 새 해의 공장 땅값: 어느 동의 것인지와 3.3㎡당 값. */
export function landPriceOf(deals: FactoryDeals | undefined) {
  const last = deals && pricedYears(deals).at(-1);
  // 「가람시 새벽면 한울리」 → 「한울리」. 여러 동에 걸치면 어느 하나의 이름을 붙이지 않아요.
  const [region, ...others] = deals?.regions ?? [];
  const town = others.length === 0 ? region?.name?.split(" ").at(-1) : undefined;
  return last && { town, price: say(last.value) };
}

/** 단지가 걸친 동의 공장·창고 실거래. 지번이 가려진 거래가 많아 단지 안의 것만 고를 수는 없어요. */
export function ComplexDeals({ ids }: { readonly ids: readonly string[] }): React.ReactElement {
  const t = useTranslations("find.complex.deals");
  const read = useFactoryDeals(ids);
  const traded = read.data && read.data.years.length > 0 ? read.data : undefined;
  return (
    <PanelSection
      id="trades"
      title={t("title")}
      side={
        traded && (
          <Text typography="caption" color="tertiary">
            {t("side")}
          </Text>
        )
      }
    >
      {read.isPending ? (
        <Skeleton size="block" />
      ) : read.isLoadingError ? (
        <Result
          failed
          title={t("failed")}
          action={
            <Button size="s" color="neutral" variant="weak" onPress={() => void read.refetch()}>
              {t("again")}
            </Button>
          }
        />
      ) : traded ? (
        <Traded of={traded} />
      ) : (
        <Text as="p" typography="body-small" color="tertiary">
          {t(read.data?.regions.length ? "none" : "unknown")}
        </Text>
      )}
    </PanelSection>
  );
}

function Traded({ of }: { readonly of: FactoryDeals }) {
  const { regions, years, recent } = of;
  const t = useTranslations("find.complex.deals");
  const [all, setAll] = useState(false);
  const names = new Map(regions.map(({ legal_dong_code, name }) => [legal_dong_code, name]));
  const [first = "", ...others] = [...names.values()].filter((name) => typeof name === "string");
  const priced = pricedYears(of);
  const last = priced.at(-1);
  const going = years.at(-1)?.year === new Date().getFullYear() ? years.at(-1)?.year : undefined;
  return (
    <Stack gap="16">
      <Text as="p" typography="body-small" color="secondary">
        {t("where", {
          places: others.length > 0 ? t("andMore", { one: first, count: others.length }) : first,
        })}
      </Text>
      {last && (
        <Trend
          label={t("trend", {
            years: priced
              .map(({ year, value }) => t("year", { year, price: say(value) }))
              .join(", "),
          })}
          years={priced}
          last={say(last.value)}
        />
      )}
      {going !== undefined && (
        <Text as="p" typography="caption" color="tertiary">
          {t("going", { year: going })}
        </Text>
      )}
      <Dated
        of={recent.slice(0, all ? undefined : DEALS).map((deal) => ({
          day: deal.deal_date,
          value: formatPrice(deal.deal_amount_10k_krw * 10_000),
          notes: [
            names.get(deal.legal_dong_code),
            deal.land_area_m2 != null && t("land", { area: formatAreaM2(deal.land_area_m2) }),
            deal.building_area_m2 != null &&
              t("building", { area: formatAreaM2(deal.building_area_m2) }),
            deal.land_use,
          ],
          marks: deal.share_dealing_type ? [deal.share_dealing_type] : [],
        }))}
      />
      {!all && recent.length > DEALS && (
        <Button block color="neutral" variant="weak" onPress={() => setAll(true)}>
          {t("more", { count: recent.length })}
        </Button>
      )}
    </Stack>
  );
}
