/** @jsxImportSource @perfectory/ui */
"use client";

import { formatAreaM2, formatPrice } from "@perfectory/korean";
import { Button, PanelSection, Result, Skeleton, Stack, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { Dated, Quiet } from "@/features/parcel/fact";
import { pricesOf, townsOf } from "@/lib/deals/per-area";
import { useAgainst } from "@/lib/deals/use-against";
import { formatPricePerPyeong } from "@/lib/listings/format";
import { type DealsWhere, type FactoryDeals, fetchFactoryDeals } from "@/lib/search/data-api";
import { DealsChart, type OwnPrices } from "./deals-chart";

/** 처음에 보이는 거래. */
const DEALS = 3;

/** 단지가 걸친 동이나 필지가 있는 동의 공장·창고 실거래. 단지 머리의 값과 「실거래」가 같은 답을 봐요. */
export const useFactoryDeals = (where: DealsWhere, enabled = true) =>
  useQuery({
    queryKey: ["panel", "factory-deals", "pnu" in where ? where.pnu.slice(0, 10) : where],
    queryFn: ({ signal }) => fetchFactoryDeals(where, signal),
    staleTime: 5 * 60_000,
    enabled,
  });

/** 가장 새 해의 공장 실거래, 땅 기준: 어느 동의 것인지와 3.3㎡당 값. */
export function landPriceOf(deals: FactoryDeals | undefined) {
  const last = deals && pricesOf(deals, "land").at(-1);
  // 여러 동에 걸치면 어느 하나의 이름을 붙이지 않아요.
  const town = deals?.regions.length === 1 ? townsOf(deals).names[0] : undefined;
  return last && { town, price: formatPricePerPyeong(last.value * 10_000) };
}

type T = ReturnType<typeof useTranslations<"find.factoryDeals">>;
/** 어느 동의 거래인지 이름으로 말해요. 단지의 거래로 읽히지 않게요. */
function titleOf(t: T, deals: FactoryDeals | undefined): string {
  const { names, kind, many } = townsOf(deals ?? { regions: [] });
  const [one] = names;
  if (!one) return t("title");
  return t("titleOf", {
    places: many ? t("many", { one, count: names.length, kind }) : names.join("·"),
  });
}

/** 제목이 줄인 동의 이름 모두. */
function Towns({ of }: { readonly of: FactoryDeals }) {
  const t = useTranslations("find.factoryDeals");
  const [all, setAll] = useState(false);
  const { names, kind, many } = townsOf(of);
  if (!many) return null;
  if (all) return <Quiet>{names.join(" · ")}</Quiet>;
  return (
    <TextButton size="caption" color="neutral" underline onPress={() => setAll(true)}>
      {t("names", { kind })}
    </TextButton>
  );
}

/** 그 동의 공장·창고 실거래. 지번이 가려진 거래가 많아 단지나 필지의 것만 고를 수는 없어요. */
export function FactoryDealsOf({
  id,
  where,
  own,
  chart = true,
}: {
  /** 판의 위에 붙은 탭이 찾아오는 이름. */
  readonly id?: string | undefined;
  readonly where: DealsWhere;
  /** 그래프에 같이 놓을 이 땅의 것. */
  readonly own?: OwnPrices | undefined;
  /** 같은 판의 위에 이미 그렸으면 끈다. */
  readonly chart?: boolean;
}): React.ReactElement {
  const t = useTranslations("find.factoryDeals");
  const read = useFactoryDeals(where);
  const of = "pnu" in where ? "parcel" : "complex";
  const traded = read.data?.years.length ? read.data : undefined;
  return (
    <PanelSection {...(id && { id })} title={titleOf(t, traded)}>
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
        <Stack gap="24">
          <Stack gap="4">
            <Text as="p" typography="body-small" color="secondary">
              {t("not", { of })}
            </Text>
            <Towns of={traded} />
          </Stack>
          {chart && <DealsChart town={traded} own={own} />}
          <Recent of={traded} />
        </Stack>
      ) : (
        <Text as="p" typography="body-small" color="tertiary">
          {read.data?.regions.length ? t("none") : t("unknown", { of })}
        </Text>
      )}
    </PanelSection>
  );
}

/** 그 동에서 요즘 팔린 것과, 그해 가운데 값과 얼마나 다른지. */
function Recent({ of }: { readonly of: FactoryDeals }) {
  const { regions, recent } = of;
  const t = useTranslations("find.factoryDeals");
  const note = useTranslations("find.against");
  const against = useAgainst(of);
  const [all, setAll] = useState(false);
  const names = new Map(regions.map(({ legal_dong_code, name }) => [legal_dong_code, name]));
  return (
    <Stack gap="16">
      <Stack gap="4">
        <Text as="h3" typography="body" strong>
          {t("recent")}
        </Text>
        {recent.some((deal) => deal.land_area_m2) && <Quiet>{note("note")}</Quiet>}
      </Stack>
      <Dated
        of={recent.slice(0, all ? undefined : DEALS).map((deal) => ({
          day: deal.deal_date,
          value: formatPrice(deal.deal_amount_10k_krw * 10_000),
          notes: [
            names.size > 1 && names.get(deal.legal_dong_code),
            deal.land_area_m2 != null && t("land", { area: formatAreaM2(deal.land_area_m2) }),
            deal.building_area_m2 != null &&
              t("building", { area: formatAreaM2(deal.building_area_m2) }),
            deal.land_use,
          ],
          against: against(deal),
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
