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
import { useState } from "react";
import { Dated, Quiet } from "@/features/parcel/fact";
import { isInferred } from "@/features/parcel/facts/real-transaction/real-transaction";
import { DEAL_KINDS } from "@/lib/deals/on-map";
import {
  insideOf,
  type Place,
  placeOf,
  pricedOf,
  pricesOf,
  townsOf,
  wholeOf,
} from "@/lib/deals/per-area";
import { useAgainst } from "@/lib/deals/use-against";
import findDealsWords from "@/lib/i18n/messages/find-deals.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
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

const useTranslations = translationsFrom(findDealsWords);

/** 처음에 보이는 거래. */
const DEALS = 3;
/** 단지 안의 값이 동의 값보다 이만큼 넘게 묵었으면 판의 머리에 쓰지 않아요. */
const STALE_YEARS = 2;
const PLACES = ["inside", "town"] as const satisfies readonly Place[];

/** 단지가 걸친 동이나 필지가 있는 동의 실거래 한 가지. 단지 머리의 값과 「실거래」가 같은 답을 봐요. */
export const useTownDeals = (where: DealsWhere, asked: DealsAsked, enabled = true) =>
  useQuery({
    queryKey: ["panel", "deals", "pnu" in where ? where.pnu.slice(0, 10) : where, asked],
    queryFn: ({ signal }) => fetchTownDeals(where, asked, signal),
    staleTime: 5 * 60_000,
    enabled,
  });

/** 가운데 값이 있는 가장 새 해의 공장 실거래, 땅 기준: 단지 안의 것인지 어느 동의 것인지와 3.3㎡당 값. */
export function landPriceOf(deals: TownDeals | undefined) {
  const last = deals && pricesOf(deals, "land").at(-1);
  const within = deals && insideOf(deals);
  const own = within && pricesOf(within, "land").at(-1);
  if (own && own.at >= (last?.at ?? own.at) - STALE_YEARS) {
    return { inside: true, price: formatPricePerPyeong(own.value * 10_000) };
  }
  // 여러 동에 걸치면 어느 하나의 이름을 붙이지 않아요.
  const town = deals?.regions.length === 1 ? townsOf(deals).names[0] : undefined;
  return last && { town, price: formatPricePerPyeong(last.value * 10_000) };
}

/** 용도지역을 고르지 않았을 때 보일 묶음: 지도에서 누른 값이나 물은 땅의 것, 그 묶음의 거래가 없거나 모르면 거래가 가장 많은 것. */
function homeOf({ zone, zones }: TownDeals, pressed = zone): ZoneGroup | "all" {
  const known = zones.groups.filter((group) => group.zone !== "other");
  const most = [...known].sort((one, other) => other.deal_count - one.deal_count)[0];
  return (known.find((group) => group.zone === pressed) ?? most ?? zones.groups[0])?.zone ?? "all";
}

/** 단지 안과 동 전체 가운데 고른 곳의 거래. 안의 것을 모르면 고를 수 없어 `place` 가 없어요. */
function usePlace(deals: TownDeals | undefined) {
  const [chosen, setPlace] = useState<Place>();
  const inside = deals && insideOf(deals);
  if (!inside) return { data: deals && wholeOf(deals), setPlace };
  // 단지 안에서 팔린 것이 없으면 동의 것부터 보여요.
  const place = chosen ?? (inside.inside?.deal_count ? "inside" : "town");
  return {
    data: place === "inside" ? inside : wholeOf(deals),
    place,
    setPlace,
    inside: inside.inside,
  };
}

/** 무엇에서 물은 거래인지: 필지, 산업단지, 동 자신. */
const ofWhere = (where: DealsWhere) => {
  if ("pnu" in where) return "parcel" as const;
  return "dong" in where ? ("town" as const) : ("complex" as const);
};

/** 고른 거래의 종류와 용도지역, 그 답. 그래프와 목록이 같은 것을 보게 한 곳에서 골라요. */
export function useTown(
  where: DealsWhere,
  first: DealKind,
  {
    landUse,
    zone: pressed,
    enabled = true,
  }: {
    /** 지도에 적힌 토지 값의 용도지역. */
    readonly zone?: ZoneGroup | null | undefined;
    /** 필지에 적힌 용도지역. */
    readonly landUse?: string | undefined;
    readonly enabled?: boolean;
  } = {},
) {
  const [kind, setKind] = useState(first);
  const [chosen, setZone] = useState<ZoneGroup | "all">();
  const of = ofWhere(where);
  const near = of === "complex" ? { zone: "industrial" as const } : { land_use: landUse };
  const start = useTownDeals(where, { kind, ...(kind === "land" && near) }, enabled);
  const zone =
    kind === "land" && start.data
      ? (chosen ?? homeOf(start.data, pressed ?? undefined))
      : undefined;
  const same = zone === undefined || zone === (start.data?.zone ?? "all");
  const other = useTownDeals(where, { kind, zone: zone === "all" ? undefined : zone }, !same);
  const read = same ? start : other;
  return {
    of,
    ids: "complexes" in where ? where.complexes : [],
    kind,
    setKind: (next: DealKind) => {
      setZone(undefined);
      setKind(next);
    },
    zone,
    setZone,
    zones: start.data?.zones,
    read,
    ...usePlace(read.data),
  };
}
export type TownRead = ReturnType<typeof useTown>;

type T = ReturnType<typeof useTranslations<"find.townDeals">>;
/** 단지 안의 거래인지, 아니면 어느 동의 거래인지 이름으로 말해요. */
function titleOf(t: T, kind: DealKind, deals: TownDeals | undefined): string {
  if (deals?.inside) return t("titleInside", { kind });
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
        items={DEAL_KINDS.map((value) => ({ value, label: t(`kinds.${value}`) }))}
        onChange={town.setKind}
      />
      {kind === "land" && zones && zones.groups.length > 1 && (
        <Select
          label={t("zone")}
          none={t("everyZone")}
          value={zone === "all" ? undefined : zone}
          options={zones.groups.map((group) => ({
            value: group.zone,
            // 수는 동 전체의 것이라 단지 안을 볼 때는 적지 않아요.
            label: town.data?.inside
              ? named(group.zone)
              : t("zoneCount", { zone: named(group.zone), count: group.deal_count }),
          }))}
          onChange={(next) => town.setZone(next ?? "all")}
        />
      )}
    </Stack>
  );
}

/** 고른 것의 그래프. 용도지역을 모두 보면 값이 섞이므로 값은 묶음마다 말해요. */
export function TownChart({
  town: { kind, zone, setZone, data },
  own,
  small = false,
}: {
  readonly town: TownRead;
  readonly own: OwnPrices | undefined;
  /** 판이 이미 다른 값을 크게 말했다. */
  readonly small?: boolean;
}): React.ReactElement | null {
  if (!data) return null;
  if (zone === "all") return <DealsByZone key={placeOf(data)} town={data} onZone={setZone} />;
  return (
    <DealsChart
      key={`${kind} ${zone} ${placeOf(data)}`}
      town={data}
      own={own}
      zone={zone}
      small={small}
    />
  );
}

/** 단지 안의 거래가 몇 건이고, 무엇을 거기에 세지 않았는지. */
function Inside({
  town: { inside, ids },
}: {
  readonly town: Pick<TownRead, "inside" | "ids">;
}): React.ReactElement | null {
  const t = useTranslations("find.townDeals.inside");
  if (!inside) return null;
  // 단지 자신의 경계가 있으면 경계 없는 구역의 땅도 그 안에서 세었을 수 있어, 구역만으로 셌을 때만 말해요.
  const none = inside.undrawn_complex_ids;
  const undrawn = ids[0] && none.includes(ids[0]) ? none.length - 1 : 0;
  const left = [
    ["boundaryOnly", inside.boundary_only_count],
    ["unknown", inside.unknown_place_count],
    ["undrawn", undrawn],
  ] as const;
  return (
    <Stack gap="4">
      {(inside.deal_count > 0 || inside.unknown_place_count > 0) && (
        <Text as="p" typography="body" strong>
          {t("count", { count: inside.deal_count })}
        </Text>
      )}
      {inside.deal_count > 0 && <Quiet>{t("guessed")}</Quiet>}
      {left.map(([key, count]) => count > 0 && <Quiet key={key}>{t(key, { count })}</Quiet>)}
    </Stack>
  );
}

/** 단지 안과 동 전체 가운데 무엇을 볼지와, 보고 있는 것이 어디의 거래인지. */
function Where({ town }: { readonly town: TownRead }): React.ReactElement {
  const t = useTranslations("find.townDeals");
  const { of, place, data } = town;
  return (
    <>
      {place && (
        <Stack align="start">
          <SegmentedControl
            label={t("place")}
            value={place}
            items={PLACES.map((value) => ({ value, label: t(`places.${value}`) }))}
            onChange={town.setPlace}
          />
        </Stack>
      )}
      {place === "inside" ? (
        <Inside town={town} />
      ) : (
        data &&
        data.years.length > 0 && (
          <Stack gap="4">
            {of !== "town" && (
              <Text as="p" typography="body-small" color="secondary">
                {t("not", { of })}
              </Text>
            )}
            {data.regions_partial && <Quiet>{t("partial")}</Quiet>}
            <Towns of={data} />
          </Stack>
        )
      )}
    </>
  );
}

/** 단지 안이나 그 동의 실거래. 지번이 가려진 거래가 많아 필지의 것만 고를 수는 없어요. */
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
  const { of, kind, zone, read, data } = town;
  return (
    <PanelSection {...(id && { id })} title={titleOf(t, kind, data)}>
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
        ) : (
          <>
            <Where town={town} />
            {data?.years.length ? (
              <>
                {!picked && <TownChart town={town} own={own} />}
                <Recent key={`${kind} ${zone} ${placeOf(data)} list`} of={data} />
              </>
            ) : (
              <Stack gap="4">
                {/* 자리를 모르는 거래가 있으면 없다고 하지 않아요. 몇 건인지는 위에서 말했어요. */}
                {!data?.inside?.unknown_place_count && (
                  <Text as="p" typography="body-small" color="tertiary">
                    {data?.inside || data?.regions.length
                      ? t("none", { kind, place: placeOf(data) })
                      : t("unknown", { of })}
                  </Text>
                )}
                {data && <Through of={data} />}
              </Stack>
            )}
          </>
        )}
      </Stack>
    </PanelSection>
  );
}

/** 거래가 끊긴 것인지 자료가 거기까지인 것인지 알 수 있게, 어느 날까지의 자료인지. */
function Through({ of: { as_of } }: { readonly of: TownDeals }) {
  const t = useTranslations("find.townDeals");
  if (!as_of) return null;
  const [, month = 0, day = 0] = as_of.split("-").map(Number);
  return <Quiet>{t("through", { month, day })}</Quiet>;
}

/** 거기서 요즘 팔린 것과, 공장이나 창고면 그해 가운데 값과 얼마나 다른지. */
function Recent({ of }: { readonly of: TownDeals }) {
  const { kind, regions, deals } = of;
  const t = useTranslations("find.townDeals");
  const note = useTranslations("find.against");
  const placed = useTranslations("find")("inferred");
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
        <Through of={of} />
        {compared && <Quiet>{note("note", { place: placeOf(of) })}</Quiet>}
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
          against: against(deal, kind),
          marks: [
            // 동 전체의 목록은 어느 자리라고 말하지 않아요.
            of.inside && isInferred(deal) && placed,
            pricedOf(deal, kind).sold === "unit" && t("unit"),
            deal.share_dealing_type,
          ].filter((mark) => typeof mark === "string"),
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
