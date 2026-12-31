/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPrice, m2ToPyeong } from "@perfectory/korean";
import {
  type ChartPick,
  LineChart,
  SegmentedControl,
  Stack,
  Table,
  Text,
  TextButton,
} from "@perfectory/ui";
import { useState } from "react";
import { Quiet, UNSAID } from "@/features/parcel/fact";
import {
  type Deal,
  isInferred,
  kindOf,
} from "@/features/parcel/facts/real-transaction/real-transaction";
import { dayLabel } from "@/features/parcel/provider-values";
import type { ParcelDocument } from "@/lib/api/parcels";
import {
  type Basis,
  countsOf,
  OPENED,
  type Place,
  percentOver,
  placeOf,
  pricedOf,
  pricesOf,
  type YearPrice,
  yearOf,
} from "@/lib/deals/per-area";
import findDealsWords from "@/lib/i18n/messages/find-deals.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { formatPricePerPyeong } from "@/lib/listings/format";
import type { DealKind, TownDeals, ZoneGroup } from "@/lib/search/data-api";

const useTranslations = translationsFrom(findDealsWords);

/** 해가 이보다 적으면 선이 말해 주는 것이 없다. */
const YEARS = 3;
const PERIODS = ["5", "10", "all"] as const;
type Period = (typeof PERIODS)[number];
type T = ReturnType<typeof useTranslations<"find.dealsChart">>;

/** 이 땅의 것: 이 땅의 거래와 해마다의 공시지가. */
export type OwnPrices = {
  readonly deals: readonly Deal[];
  readonly official: ParcelDocument["price"];
};
type Point = { readonly at: number; readonly value: number };
type Dot = Point & {
  readonly day: string;
  /** 지분만 판 것. */
  readonly share: boolean;
  /** 자리를 추정한 거래가 든 것. */
  readonly inferred: boolean;
  readonly byBuilding?: number | undefined;
  readonly prices: readonly number[];
};

/** 눈금이 어림수로 떨어지게 3.3㎡당 값으로 그린다. */
const PER = 1 / m2ToPyeong(1);
const drawnAt = <One extends Point>(of: One[]) =>
  of.map((one) => ({ ...one, value: one.value * PER }));
const say = (value: number) => formatPricePerPyeong(value * 10_000);

/** 해마다의 공시지가, 1㎡당 만원. 옛 문서는 올해 것만 말한다. */
function officialOf(price: ParcelDocument["price"]): Point[] {
  if (!price) return [];
  const years = new Map([
    ...(price.history ?? []).map((one) => [one.base_year, one.price_per_m2] as const),
    [price.base_year, price.price_per_m2] as const,
  ]);
  return [...years]
    .map(([at, won]) => ({ at, value: won / 10_000 }))
    .sort((one, other) => one.at - other.at);
}

/** 같은 날 같은 값에 팔린 것은 한 점이다: 한 건물의 호실 여럿. */
function dotsOf(deals: readonly Deal[], kind: DealKind, basis: Basis): Dot[] {
  const dots = new Map<string, Dot>();
  for (const deal of deals) {
    const { sold, basis: own, value, byBuilding } = pricedOf(deal, kind);
    const [day, amount] = [deal.deal_date, deal.deal_amount_10k_krw];
    if (own !== basis || value === undefined || !day || amount == null) continue;
    const [, month = 1, date = 1] = day.split("-").map(Number);
    const key = `${day} ${say(value)} ${sold}`;
    const same = dots.get(key);
    dots.set(key, {
      // 한 해의 자리는 그해 한가운데다.
      at: yearOf(deal) - 0.5 + (month - 1 + date / 31) / 12,
      value,
      day,
      share: sold === "share",
      inferred: isInferred(deal) || same?.inferred === true,
      byBuilding,
      prices: [...(same?.prices ?? []), amount * 10_000],
    });
  }
  return [...dots.values()];
}

/** 그래프에 찍는 점과 그 이름. 추정한 자리의 거래가 들었으면 이름이 그렇다고 말한다. */
const ownDots = (t: T, dots: Dot[]) => ({
  name: t("own", { inferred: dots.some(({ inferred }) => inferred) ? "some" : "none" }),
  of: drawnAt(dots),
});

/** 건수는 땅으로 나눈 것과 다를 때만 있다: 넓이가 빈 거래가 서로 다르다. */
type Built = { readonly price: string; readonly count: number };
type Said = {
  readonly title: string;
  readonly notes: (string | false)[];
  /** 같은 거래를 건물 넓이로 나눈 값. */
  readonly byBuilding?: Built | undefined;
  /** 값 없이 거래 수만 있는 해는 `few`. */
} & (
  | { readonly price: string; readonly few?: never }
  | { readonly price?: never; readonly few: number }
);
type Shown = {
  readonly kind: DealKind;
  /** 가운데 값이 어디의 것인지. */
  readonly place: Place;
  readonly line: YearPrice[];
  /** 통째로 판 건물을 땅으로 나눈 값의 선일 때, 같은 거래를 건물로 나눈 값. */
  readonly byBuilding: YearPrice[];
  readonly builtCounts: Point[];
  readonly dots: Dot[];
  readonly official: Point[];
  readonly counts: Point[];
};

/** 그 해나 점, 고르지 않았으면 마지막 해가 말하는 것. `placed` 는 자리를 추정한 거래에 붙이는 말이다. */
function readout(
  t: T,
  placed: string,
  picked: ChartPick | undefined,
  shown: Shown,
): Said | undefined {
  const dot = picked && "dot" in picked ? shown.dots[picked.dot] : undefined;
  if (dot) return dotSays(t, placed, dot);
  if (picked && "at" in picked) return yearSays(t, picked.at, shown);
  const last = shown.line.at(-1);
  if (!last) return undefined;
  return {
    title: t("middleIn", { year: last.at, place: shown.place }),
    price: say(last.value),
    byBuilding: byBuildingIn(shown, last.at),
    notes: [
      // 층과 쓰임이 다른 것들의 가운데 값이라, 해마다 팔린 것이 달라 오르내린다.
      shown.kind !== "commercial" && since(t, shown.line),
      last.at === new Date().getFullYear() && t("going", { year: last.at }),
    ],
  };
}

const byBuildingIn = (shown: Shown, year: number): Built | undefined => {
  const [one, built, land] = [shown.byBuilding, shown.builtCounts, shown.counts].map((of) =>
    of.find(({ at }) => at === year),
  );
  return (
    one && { price: say(one.value), count: built?.value === land?.value ? 0 : (built?.value ?? 0) }
  );
};

function dotSays(t: T, placed: string, dot: Dot): Said {
  const { day, value, share, inferred, prices, byBuilding } = dot;
  return {
    title: t("ownOn", { day: dayLabel(day) }),
    price: say(value),
    byBuilding: byBuilding === undefined ? undefined : { price: say(byBuilding), count: 0 },
    notes: [
      t("sold", { price: formatPrice(prices[0] ?? 0) }),
      prices.length > 1 && t("same", { count: prices.length }),
      share && t("share"),
      inferred && placed,
    ],
  };
}

function yearSays(t: T, at: number, shown: Shown): Said | undefined {
  const { place, line, official, counts } = shown;
  const middle = line.find((one) => one.at === at);
  const stated = official.find((one) => one.at === at);
  const count = counts.find((one) => one.at === at)?.value;
  const then = stated !== undefined && t("officialThen", { price: say(stated.value) });
  if (middle) {
    return {
      title: t("middleIn", { year: at, place }),
      price: say(middle.value),
      byBuilding: byBuildingIn(shown, at),
      notes: [t("deals", { count: count ?? 0 }), then],
    };
  }
  if (count) return { title: t("middleIn", { year: at, place }), few: count, notes: [then] };
  return stated && { title: t("officialIn", { year: at }), price: say(stated.value), notes: [] };
}

/** 고른 용도지역의 최근 세 해를 합친 값. 동 하나의 한 해에는 다섯 건도 안 될 때가 많다. */
function zoneSays(
  t: T,
  { zone, name }: { zone: ZoneGroup; name: string },
  { from, to, groups }: TownDeals["zones"],
): Said | undefined {
  const sold = groups.find((group) => group.zone === zone);
  if (!sold) return undefined;
  const { median_10k_krw_per_m2: middle, deal_count: count } = sold.whole_price;
  const title = t("zoneIn", { zone: name });
  const days = t("zoneFrom", { from: dayLabel(from), to: dayLabel(to) });
  const left = sold.deal_count - count;
  return middle == null
    ? { title, few: count, notes: [days, left > 0 && t("left", { all: sold.deal_count, left })] }
    : {
        title,
        price: say(middle),
        notes: [days, t("used", { all: sold.deal_count, left, count })],
      };
}

/** 보이는 동안 얼마나 올랐는지. */
function since(t: T, line: YearPrice[]): string | false {
  const [first, last] = [line[0], line.at(-1)];
  if (!first || !last || first === last) return false;
  const percent = percentOver(last.value, first.value);
  return t("since", {
    year: first.at,
    percent: Math.abs(percent),
    way: percent > 0 ? "up" : percent < 0 ? "down" : "same",
  });
}

/** 그릴 수 있는 것: 통째로 판 것과 호실. 어느 것도 해가 모자라면 비어 있다. */
const drawnOf = (town: Pick<TownDeals, "years">): Basis[] =>
  (["land", "building"] as const).filter((basis) => pricesOf(town, basis).length >= YEARS);

/** 이 땅에서 팔린 것이 호실뿐이면 호실이다. 통째로 열면 이 땅의 점이 하나도 없다. 상가는 거의 호실이다. */
function firstBasis(kind: DealKind, own: readonly Deal[]): Basis {
  const units = own.length > 0 ? dotsOf(own, kind, "land").length === 0 : kind === "commercial";
  return units ? "building" : "land";
}

/** 값을 그대로 견주면 안 되는 까닭. 호실만의 값은 공장 한 채의 값으로 읽힌다. */
function cautionOf(t: T, kind: DealKind, basis: Basis): string | false {
  if (kind === "commercial") return t("floors");
  return kind === "factory" && basis === "building" && t("units");
}

/** 고른 기간에 드는 것과 그 처음과 끝. 거래가 없던 해도 공개된 첫 해부터 0건으로 보인다. */
function within(all: Shown, period: Period) {
  const ats = [...all.counts, ...all.official, ...all.dots].map(({ at }) => Math.ceil(at - 0.5));
  const [first, to] = [Math.min(OPENED, ...ats), Math.max(...ats)];
  const from = period === "all" ? first : Math.max(first, to - Number(period) + 1);
  const shown = <One extends Point>(of: readonly One[]) => of.filter(({ at }) => at >= from - 0.5);
  const seen: Shown = {
    kind: all.kind,
    place: all.place,
    line: shown(all.line),
    byBuilding: all.byBuilding,
    builtCounts: all.builtCounts,
    dots: shown(all.dots),
    official: shown(all.official),
    counts: shown(all.counts),
  };
  return { from, to, long: to - first >= Number(PERIODS[0]), seen };
}

/** 동의 가운데 값이 해마다 어떻게 움직였는지, 그 위에 이 땅의 거래와 공시지가. 눈금은 늘 3.3㎡당 값 하나다. */
export function DealsChart(of: ChartOf): React.ReactElement | null {
  const t = useTranslations("find.dealsChart");
  const named = useTranslations("find.zones");
  const { town, zone } = of;
  const [first, ...rest] = drawnOf(town);
  // 판이 이미 값을 말했으면 최근 세 해를 합친 값을 하나 더 세우지 않는다.
  const whole =
    zone && !of.small ? zoneSays(t, { zone, name: named(zone) }, town.zones) : undefined;
  if (first) return <Drawn {...of} drawn={[first, ...rest]} whole={whole} />;
  if (whole) return <Readout basis="land" said={whole} />;
  return town.years.length > 0 ? <Quiet>{t("tooFew", { place: placeOf(town) })}</Quiet> : null;
}

type ChartOf = {
  readonly town: TownDeals;
  readonly own?: OwnPrices | undefined;
  /** 토지에서 고른 용도지역. 해를 고르기 전에는 최근 세 해를 합친 값을 말한다. */
  readonly zone?: ZoneGroup | undefined;
  /** 판이 이미 값을 크게 말했다: 그래프는 값을 또 세우지 않고, 고른 해의 것만 한 줄로 적는다. */
  readonly small?: boolean;
};

function Drawn({
  town,
  own,
  drawn,
  whole,
  small,
}: ChartOf & { readonly drawn: [Basis, ...Basis[]]; readonly whole: Said | undefined }) {
  const t = useTranslations("find.dealsChart");
  const placed = useTranslations("find")("inferred");
  const { kind } = town;
  const sold = own?.deals.filter((deal) => kindOf(deal) === kind) ?? [];
  const [chosen, setBasis] = useState(() => firstBasis(kind, sold));
  const [period, setPeriod] = useState<Period>("all");
  const [picked, setPicked] = useState<ChartPick>();
  const [table, setTable] = useState(false);
  const basis = drawn.includes(chosen) ? chosen : drawn[0];

  const place = placeOf(town);
  const all = {
    kind,
    place,
    line: pricesOf(town, basis),
    byBuilding: basis === "land" ? pricesOf(town, "whole") : [],
    builtCounts: countsOf(town, "whole"),
    dots: dotsOf(sold, kind, basis),
    official: basis === "land" ? officialOf(own?.official) : [],
    counts: countsOf(town, basis),
  };
  const { from, to, long, seen } = within(all, period);
  const { line, dots, official, counts } = seen;
  const end = line.at(-1);
  const said = picked || !whole ? readout(t, placed, picked, seen) : whole;
  const turn = <Value,>(set: (value: Value) => void) => {
    return (value: Value) => {
      setPicked(undefined);
      set(value);
    };
  };
  return (
    <Stack gap="16">
      <Choices
        basis={basis}
        drawn={drawn}
        period={long ? period : undefined}
        onBasis={turn(setBasis)}
        onPeriod={turn(setPeriod)}
      />
      <Means of={kind === "land" ? "soil" : basis} basis={basis} official={official.length > 1} />
      {said && (
        <Says
          small={small}
          basis={basis}
          said={said}
          note={cautionOf(t, kind, basis)}
          picked={picked !== undefined}
        />
      )}
      {table ? (
        <YearTable from={from} to={to} {...seen} />
      ) : (
        <LineChart
          label={t("label", { kind, basis })}
          from={from}
          to={to}
          line={{ name: t("middle", { place }), of: drawnAt(line) }}
          dots={ownDots(t, dots)}
          // 한 해뿐이면 선이 되지 않는다. 그 해를 고르면 글로 말한다.
          beside={{ name: t("official"), of: official.length > 1 ? drawnAt(official) : [] }}
          bars={{ name: t("count"), of: counts }}
          picked={picked}
          onPick={setPicked}
          say={(at) => {
            const of = readout(t, placed, { at }, seen);
            if (!of) return "";
            const also = of.byBuilding && t("byBuilding", of.byBuilding);
            return [of.title, priceOf(t, of), also, ...of.notes].filter(Boolean).join(", ");
          }}
          tick={(value) => say(value / PER)}
        />
      )}
      {!table && !picked && whole && end && (
        <Quiet>
          {t("dotAt", { year: end.at, price: say(end.value), whole: whole.price ?? "none" })}
        </Quiet>
      )}
      <TextButton size="caption" color="neutral" underline onPress={() => setTable(!table)}>
        {t(table ? "asChart" : "asTable")}
      </TextButton>
    </Stack>
  );
}

/** 무엇을 무엇으로 나눈 값이고 무엇을 뺐는지. */
function Means({ of, basis, official }: { of: Basis | "soil"; basis: Basis; official: boolean }) {
  const t = useTranslations("find.dealsChart");
  return (
    <Stack gap="4">
      <Quiet>{t("means", { of })}</Quiet>
      <Quiet>{t("counted", { basis })}</Quiet>
      {official && <Quiet>{t("officialMeans")}</Quiet>}
    </Stack>
  );
}

/** 고를 것이 하나뿐인 줄은 보이지 않는다. */
function Choices({
  basis,
  drawn,
  period,
  onBasis,
  onPeriod,
}: {
  basis: Basis;
  drawn: Basis[];
  period: Period | undefined;
  onBasis: (basis: Basis) => void;
  onPeriod: (period: Period) => void;
}) {
  const t = useTranslations("find.dealsChart");
  if (drawn.length < 2 && !period) return null;
  return (
    <Stack row wrap gap="8" between>
      {drawn.length > 1 && (
        <SegmentedControl
          label={t("basis")}
          value={basis}
          items={drawn.map((value) => ({ value, label: t(value) }))}
          onChange={onBasis}
        />
      )}
      {period && (
        <SegmentedControl
          label={t("period")}
          value={period}
          items={PERIODS.map((value) => ({ value, label: t(`periods.${value}`) }))}
          onChange={onPeriod}
        />
      )}
    </Stack>
  );
}

const priceOf = (t: T, { price, few }: Said) => price ?? t("few", { count: few });

interface Saying {
  readonly basis: Basis;
  readonly said: Said;
  readonly note?: string | false;
  /** 고른 해나 점의 것인지. */
  readonly picked?: boolean;
}

const Says = ({ small, ...of }: Saying & { readonly small?: boolean | undefined }) =>
  small ? <Lines {...of} /> : <Readout {...of} />;

function Readout({ basis, said, note }: Saying) {
  const t = useTranslations("find.dealsChart");
  return (
    <Stack gap="4">
      <Text typography="body-small" color="secondary">
        {t("per", { basis, title: said.title })}
      </Text>
      <Text typography="headline">
        {said.price === undefined ? priceOf(t, said) : t("price", { price: said.price })}
      </Text>
      {said.byBuilding && (
        <Text typography="body-small" color="secondary">
          {t("byBuilding", said.byBuilding)}
        </Text>
      )}
      <Text typography="caption" color="tertiary">
        {said.notes.filter(Boolean).join(" · ")}
      </Text>
      {note && <Quiet>{note}</Quiet>}
    </Stack>
  );
}

/** 큰 값 없이 두 줄: 무엇의 선인지와 오르내림, 해를 고르면 그해의 값. 줄 수가 같아 고르는 동안 그래프가 밀리지 않는다. */
function Lines({ basis, said, note, picked }: Saying) {
  const t = useTranslations("find.dealsChart");
  const notes = said.notes.filter(Boolean);
  const value = [
    said.price === undefined ? priceOf(t, said) : t("price", { price: said.price }),
    said.byBuilding && t("byBuilding", said.byBuilding),
  ];
  return (
    <Stack gap="4">
      <Text typography="body-small" color="secondary">
        {t("per", { basis, title: picked ? said.title : t("yearlyMiddle") })}
      </Text>
      <Text typography="body-small">
        {[...(picked ? value : []), ...notes].filter(Boolean).join(" · ") || t("pickYear")}
      </Text>
      {note && <Quiet>{note}</Quiet>}
    </Stack>
  );
}

function YearTable({
  from,
  to,
  place,
  line,
  official,
  counts,
}: Shown & { readonly from: number; readonly to: number }) {
  const t = useTranslations("find.dealsChart");
  const years = Array.from({ length: to - from + 1 }, (_, order) => to - order);
  const priceIn = (of: Point[], year: number) => {
    const one = of.find(({ at }) => at === year);
    return one ? say(one.value) : UNSAID;
  };
  return (
    <Stack gap="8">
      <Table
        label={t("table")}
        rows={years}
        rowKey={(year) => year}
        columns={[
          { title: t("year"), rowHeader: true, cell: (year) => t("yearOf", { year }) },
          {
            title: t("middle", { place }),
            align: "end",
            nowrap: true,
            cell: (year) => priceIn(line, year),
          },
          {
            title: t("count"),
            align: "end",
            nowrap: true,
            // 공개되기 전의 해는 거래가 없던 것이 아니라 모르는 것이다.
            cell: (year) =>
              year < OPENED
                ? UNSAID
                : t("times", { count: counts.find(({ at }) => at === year)?.value ?? 0 }),
          },
          ...(official.length > 0
            ? [
                {
                  title: t("officialShort"),
                  align: "end" as const,
                  nowrap: true,
                  cell: (year: number) => priceIn(official, year),
                },
              ]
            : []),
        ]}
      />
      {from < OPENED && <Quiet>{t("unopened", { year: OPENED })}</Quiet>}
    </Stack>
  );
}
