/** @jsxImportSource @perfectory/ui */
"use client";

import { formatAreaM2, formatPrice } from "@perfectory/korean";
import {
  Button,
  PanelSection,
  Result,
  SegmentedControl,
  Select,
  Skeleton,
  Stack,
  Text,
  TextButton,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { Dated, Quiet } from "@/features/parcel/fact";
import { pricesOf, townsOf } from "@/lib/deals/per-area";
import { useAgainst } from "@/lib/deals/use-against";
import { formatPricePerPyeong } from "@/lib/listings/format";
import {
  type DealKind,
  type DealsAsked,
  type DealsWhere,
  fetchTownDeals,
  type TownDeals,
  type ZoneGroup,
} from "@/lib/search/data-api";
import { DealsByZone } from "./deals-by-zone";
import { DealsChart, type OwnPrices } from "./deals-chart";

/** 처음에 보이는 거래. */
const DEALS = 3;
const KINDS = ["factory", "land", "commercial"] as const satisfies readonly DealKind[];

/** 단지가 걸친 동이나 필지가 있는 동의 실거래 한 가지. 단지 머리의 값과 「실거래」가 같은 답을 봐요. */
export const useTownDeals = (where: DealsWhere, asked: DealsAsked, enabled = true) =>
  useQuery({
    queryKey: ["panel", "deals", "pnu" in where ? where.pnu.slice(0, 10) : where, asked],
    queryFn: ({ signal }) => fetchTownDeals(where, asked, signal),
    staleTime: 5 * 60_000,
    enabled,
  });

/** 가운데 값이 있는 가장 새 해의 공장 실거래, 땅 기준: 어느 동의 것인지와 3.3㎡당 값. */
export function landPriceOf(deals: TownDeals | undefined) {
  const last = deals && pricesOf(deals, "land").at(-1);
  // 여러 동에 걸치면 어느 하나의 이름을 붙이지 않아요.
  const town = deals?.regions.length === 1 ? townsOf(deals).names[0] : undefined;
  return last && { town, price: formatPricePerPyeong(last.value * 10_000) };
}

/** 용도지역을 고르지 않았을 때 보일 묶음: 물은 땅의 것, 그 묶음의 거래가 없거나 모르면 거래가 가장 많은 것. */
function homeOf({ zone, zones }: TownDeals): ZoneGroup | "all" {
  const known = zones.groups.filter((group) => group.zone !== "other");
  const most = [...known].sort((one, other) => other.deal_count - one.deal_count)[0];
  return (known.find((group) => group.zone === zone) ?? most ?? zones.groups[0])?.zone ?? "all";
}

/** 고른 거래의 종류와 용도지역, 그 답. 그래프와 목록이 같은 것을 보게 한 곳에서 골라요. */
export function useTown(
  where: DealsWhere,
  first: DealKind,
  {
    landUse,
    enabled = true,
  }: {
    /** 필지에 적힌 용도지역. */
    readonly landUse?: string | undefined;
    readonly enabled?: boolean;
  } = {},
) {
  const [kind, setKind] = useState(first);
  const [chosen, setZone] = useState<ZoneGroup | "all">();
  const of = "pnu" in where ? ("parcel" as const) : ("complex" as const);
  const near = of === "parcel" ? { land_use: landUse } : { zone: "industrial" as const };
  const start = useTownDeals(where, { kind, ...(kind === "land" && near) }, enabled);
  const zone = kind === "land" && start.data ? (chosen ?? homeOf(start.data)) : undefined;
  const same = zone === undefined || zone === (start.data?.zone ?? "all");
  const other = useTownDeals(where, { kind, zone: zone === "all" ? undefined : zone }, !same);
  return {
    of,
    kind,
    setKind: (next: DealKind) => {
      setZone(undefined);
      setKind(next);
    },
    zone,
    setZone,
    zones: start.data?.zones,
    read: same ? start : other,
  };
}
export type TownRead = ReturnType<typeof useTown>;

type T = ReturnType<typeof useTranslations<"find.townDeals">>;
/** 어느 동의 거래인지 이름으로 말해요. 단지의 거래로 읽히지 않게요. */
function titleOf(t: T, kind: DealKind, deals: TownDeals | undefined): string {
  const { names, kind: named, many } = townsOf(deals ?? { regions: [] });
  const [one] = names;
  if (!one) return t("title", { kind });
  const places = many ? t("many", { one, count: names.length, kind: named }) : names.join("·");
  return t("titleOf", { places, kind });
}

/** 제목이 줄인 동의 이름 모두. */
function Towns({ of }: { readonly of: TownDeals }) {
  const t = useTranslations("find.townDeals");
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

/** 무엇의 거래를 볼지. 토지는 용도지역에 따라 값이 몇 배씩 달라 그것도 골라요. */
export function TownPicks({ town }: { readonly town: TownRead }): React.ReactElement {
  const t = useTranslations("find.townDeals");
  const named = useTranslations("find.zones");
  const { kind, zone, zones } = town;
  return (
    <Stack gap="12" align="start">
      <SegmentedControl
        label={t("kind")}
        value={kind}
        items={KINDS.map((value) => ({ value, label: t(`kinds.${value}`) }))}
        onChange={town.setKind}
      />
      {kind === "land" && zones && zones.groups.length > 1 && (
        <Select
          label={t("zone")}
          none={t("everyZone")}
          value={zone === "all" ? undefined : zone}
          options={zones.groups.map((group) => ({
            value: group.zone,
            label: t("zoneCount", { zone: named(group.zone), count: group.deal_count }),
          }))}
          onChange={(next) => town.setZone(next ?? "all")}
        />
      )}
    </Stack>
  );
}

/** 고른 것의 그래프. 용도지역을 모두 보면 값이 섞이므로 값은 묶음마다 말해요. */
export function TownChart({
  town: { kind, zone, setZone, read },
  own,
}: {
  readonly town: TownRead;
  readonly own: OwnPrices | undefined;
}): React.ReactElement | null {
  if (!read.data) return null;
  if (zone === "all") return <DealsByZone town={read.data} onZone={setZone} />;
  return <DealsChart key={`${kind} ${zone}`} town={read.data} own={own} zone={zone} />;
}

/** 그 동의 실거래. 지번이 가려진 거래가 많아 단지나 필지의 것만 고를 수는 없어요. */
export function TownDealsOf({
  id,
  town,
  own,
  picked = false,
}: {
  /** 판의 위에 붙은 탭이 찾아오는 이름. */
  readonly id?: string | undefined;
  readonly town: TownRead;
  /** 그래프에 같이 놓을 이 땅의 것. */
  readonly own?: OwnPrices | undefined;
  /** 같은 판의 위에서 이미 고르고 그렸다. */
  readonly picked?: boolean;
}): React.ReactElement {
  const t = useTranslations("find.townDeals");
  const { of, kind, zone, read } = town;
  const traded = read.data?.years.length ? read.data : undefined;
  return (
    <PanelSection {...(id && { id })} title={titleOf(t, kind, read.data)}>
      <Stack gap="24">
        {!picked && <TownPicks town={town} />}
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
          <>
            <Stack gap="4">
              <Text as="p" typography="body-small" color="secondary">
                {t("not", { of })}
              </Text>
              {traded.regions_partial && <Quiet>{t("partial")}</Quiet>}
              <Towns of={traded} />
            </Stack>
            {!picked && <TownChart town={town} own={own} />}
            <Recent key={`${kind} ${zone} list`} of={traded} />
          </>
        ) : (
          <Text as="p" typography="body-small" color="tertiary">
            {read.data?.regions.length ? t("none", { kind }) : t("unknown", { of })}
          </Text>
        )}
      </Stack>
    </PanelSection>
  );
}

/** 그 동에서 요즘 팔린 것과, 공장이나 창고면 그해 가운데 값과 얼마나 다른지. */
function Recent({ of }: { readonly of: TownDeals }) {
  const { kind, regions, deals } = of;
  const t = useTranslations("find.townDeals");
  const note = useTranslations("find.against");
  const against = useAgainst(of);
  const [all, setAll] = useState(false);
  const names = new Map(regions.map(({ legal_dong_code, name }) => [legal_dong_code, name]));
  const compared = kind === "factory" && deals.some((deal) => deal.land_area_m2);
  return (
    <Stack gap="16">
      <Stack gap="4">
        <Text as="h3" typography="body" strong>
          {t("recent")}
        </Text>
        {compared && <Quiet>{note("note")}</Quiet>}
      </Stack>
      <Dated
        of={deals.slice(0, all ? undefined : DEALS).map((deal) => ({
          day: deal.deal_date,
          value: formatPrice(deal.deal_amount_10k_krw * 10_000),
          notes: [
            names.size > 1 && names.get(deal.legal_dong_code),
            deal.land_area_m2 != null && t("land", { area: formatAreaM2(deal.land_area_m2) }),
            deal.building_area_m2 != null &&
              t("building", { area: formatAreaM2(deal.building_area_m2) }),
            deal.floor && t("floor", { floor: deal.floor }),
            deal.building_use,
            deal.jimok,
            deal.land_use,
          ],
          against: against(deal),
          marks: deal.share_dealing_type ? [deal.share_dealing_type] : [],
        }))}
      />
      {!all && deals.length > DEALS && (
        <Button block color="neutral" variant="weak" onPress={() => setAll(true)}>
          {t("more", { count: deals.length })}
        </Button>
      )}
    </Stack>
  );
}
