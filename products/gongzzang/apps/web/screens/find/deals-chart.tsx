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
import { useTranslations } from "next-intl";
import { useState } from "react";
import { Quiet, UNSAID } from "@/features/parcel/fact";
import type { Deal } from "@/features/parcel/facts/real-transaction/real-transaction";
import { dayLabel } from "@/features/parcel/provider-values";
import type { ParcelDocument } from "@/lib/api/parcels";
import {
  type Basis,
  OPENED,
  percentOver,
  perM2,
  pricesOf,
  type YearPrice,
  yearOf,
} from "@/lib/deals/per-area";
import { formatPricePerPyeong } from "@/lib/listings/format";
import type { FactoryDeals } from "@/lib/search/data-api";

/** 해가 이보다 적으면 선이 말해 주는 것이 없다. */
const YEARS = 3;
const PERIODS = ["5", "10", "all"] as const;
type Period = (typeof PERIODS)[number];
type T = ReturnType<typeof useTranslations<"find.dealsChart">>;

/** 이 땅의 것: 견줄 수 있는 거래와 해마다의 공시지가. */
export type OwnPrices = {
  readonly deals: readonly Deal[];
  readonly official: ParcelDocument["price"];
};
type Point = { readonly at: number; readonly value: number };
type Dot = Point & { readonly day: string; readonly prices: readonly number[] };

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
function dotsOf(deals: readonly Deal[], basis: Basis): Dot[] {
  const dots = new Map<string, Dot>();
  for (const deal of deals) {
    const value = perM2(deal, basis);
    const [day, amount] = [deal.deal_date, deal.deal_amount_10k_krw];
    if (value === undefined || !day || amount == null) continue;
    const [, month = 1, date = 1] = day.split("-").map(Number);
    const key = `${day} ${say(value)}`;
    dots.set(key, {
      // 한 해의 자리는 그해 한가운데다.
      at: yearOf(deal) - 0.5 + (month - 1 + date / 31) / 12,
      value,
      day,
      prices: [...(dots.get(key)?.prices ?? []), amount * 10_000],
    });
  }
  return [...dots.values()];
}

type Said = { readonly title: string; readonly price: string; readonly notes: (string | false)[] };
type Shown = {
  readonly line: YearPrice[];
  readonly dots: Dot[];
  readonly official: Point[];
};

/** 그 해나 점, 고르지 않았으면 마지막 해가 말하는 것. */
function readout(t: T, picked: ChartPick | undefined, shown: Shown): Said | undefined {
  const dot = picked && "dot" in picked ? shown.dots[picked.dot] : undefined;
  if (dot) return dotSays(t, dot);
  if (picked && "at" in picked) return yearSays(t, picked.at, shown);
  const last = shown.line.at(-1);
  if (!last) return undefined;
  return {
    title: t("middleIn", { year: last.at }),
    price: say(last.value),
    notes: [
      since(t, shown.line),
      last.faint && t("few", { count: last.count }),
      last.at === new Date().getFullYear() && t("going", { year: last.at }),
    ],
  };
}

function dotSays(t: T, { day, value, prices }: Dot): Said {
  return {
    title: t("ownOn", { day: dayLabel(day) }),
    price: say(value),
    notes: [
      t("sold", { price: formatPrice(prices[0] ?? 0) }),
      prices.length > 1 && t("same", { count: prices.length }),
    ],
  };
}

function yearSays(t: T, at: number, { line, official }: Shown): Said | undefined {
  const year = line.find((one) => one.at === at);
  const stated = official.find((one) => one.at === at);
  if (!year)
    return stated && { title: t("officialIn", { year: at }), price: say(stated.value), notes: [] };
  const { value, count, faint } = year;
  return {
    title: t("middleIn", { year: at }),
    price: say(value),
    notes: [
      faint ? t("few", { count }) : t("deals", { count }),
      stated !== undefined && t("officialThen", { price: say(stated.value) }),
    ],
  };
}

/** 보이는 동안 얼마나 올랐는지. 거래가 적어 튄 해에서는 재지 않는다. */
function since(t: T, line: YearPrice[]): string | false {
  const [first, last] = [line.find(({ faint }) => !faint), line.at(-1)];
  if (!first || !last || last.faint || first === last) return false;
  const percent = percentOver(last.value, first.value);
  return t("since", {
    year: first.at,
    percent: Math.abs(percent),
    way: percent > 0 ? "up" : percent < 0 ? "down" : "same",
  });
}

/** 그릴 수 있는 것. 땅으로도 건물로도 해가 모자라면 비어 있다. */
export const drawnOf = (town: Pick<FactoryDeals, "years">): Basis[] =>
  (["land", "building"] as const).filter((basis) => pricesOf(town, basis).length >= YEARS);

/** 동의 가운데 값이 해마다 어떻게 움직였는지, 그 위에 이 땅의 거래와 공시지가. 눈금은 늘 3.3㎡당 값 하나다. */
export function DealsChart({
  town,
  own,
}: {
  readonly town: FactoryDeals;
  readonly own?: OwnPrices | undefined;
}): React.ReactElement | null {
  const t = useTranslations("find.dealsChart");
  const drawn = drawnOf(town);
  // 호실처럼 땅 넓이가 없는 거래뿐이면 처음부터 건물 기준으로 본다. 땅 기준으로 열면 이 땅의 점이 하나도 없다.
  const unitsOnly = own?.deals.length && dotsOf(own.deals, "land").length === 0;
  const [chosen, setBasis] = useState<Basis>(unitsOnly ? "building" : "land");
  const [period, setPeriod] = useState<Period>("all");
  const [picked, setPicked] = useState<ChartPick>();
  const [table, setTable] = useState(false);
  const basis = drawn.includes(chosen) ? chosen : drawn[0];
  if (!basis) return null;

  const all = {
    line: pricesOf(town, basis),
    dots: dotsOf(own?.deals ?? [], basis),
    official: basis === "land" ? officialOf(own?.official) : [],
  };
  const ats = [...all.line, ...all.official, ...all.dots].map(({ at }) => Math.ceil(at - 0.5));
  // 거래가 없던 해도 공개된 첫 해부터 0건으로 보인다.
  const [first, to] = [Math.min(OPENED, ...ats), Math.max(...ats)];
  const long = to - first >= Number(PERIODS[0]);
  const from = period === "all" ? first : Math.max(first, to - Number(period) + 1);
  const shown = <One extends Point>(of: One[]) => of.filter(({ at }) => at >= from - 0.5);
  const [line, dots, official] = [shown(all.line), shown(all.dots), shown(all.official)];
  const said = readout(t, picked, { line, dots, official });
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
      <Stack gap="4">
        <Quiet>{t("means", { basis })}</Quiet>
        {basis === "land" && <Quiet>{t("landOnly")}</Quiet>}
        {official.length > 1 && <Quiet>{t("officialMeans")}</Quiet>}
      </Stack>
      {said && <Readout basis={basis} said={said} />}
      {table ? (
        <YearTable from={from} to={to} line={line} official={official} />
      ) : (
        <LineChart
          label={t("label", { basis })}
          from={from}
          to={to}
          line={{ name: t("middle"), of: drawnAt(line) }}
          dots={{ name: t("own"), of: drawnAt(dots) }}
          // 한 해뿐이면 선이 되지 않는다. 그 해를 고르면 글로 말한다.
          beside={{ name: t("official"), of: official.length > 1 ? drawnAt(official) : [] }}
          bars={{
            name: t("count"),
            of: line.map(({ at, count }) => ({ at, value: count })),
          }}
          picked={picked}
          onPick={setPicked}
          say={(at) => {
            const of = readout(t, { at }, { line, dots, official });
            return of ? [of.title, of.price, ...of.notes].filter(Boolean).join(", ") : "";
          }}
          tick={(value) => say(value / PER)}
        />
      )}
      <TextButton size="caption" color="neutral" underline onPress={() => setTable(!table)}>
        {t(table ? "asChart" : "asTable")}
      </TextButton>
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

function Readout({ basis, said }: { basis: Basis; said: Said }) {
  const t = useTranslations("find.dealsChart");
  return (
    <Stack gap="4">
      <Text typography="body-small" color="secondary">
        {t("per", { basis, title: said.title })}
      </Text>
      <Text typography="headline">{t("price", { price: said.price })}</Text>
      <Text typography="caption" color="tertiary">
        {said.notes.filter(Boolean).join(" · ")}
      </Text>
    </Stack>
  );
}

function YearTable({
  from,
  to,
  line,
  official,
}: {
  from: number;
  to: number;
  line: YearPrice[];
  official: Point[];
}) {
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
          { title: t("middle"), align: "end", nowrap: true, cell: (year) => priceIn(line, year) },
          {
            title: t("count"),
            align: "end",
            nowrap: true,
            // 공개되기 전의 해는 거래가 없던 것이 아니라 모르는 것이다.
            cell: (year) =>
              year < OPENED
                ? UNSAID
                : t("times", { count: line.find(({ at }) => at === year)?.count ?? 0 }),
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
