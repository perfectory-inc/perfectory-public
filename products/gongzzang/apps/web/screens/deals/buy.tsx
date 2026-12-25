/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPriceShort } from "@perfectory/korean";
import type {
  DealConditions,
  DealNotice,
  DealPurpose,
  DealRequest,
  DealRequestDetail,
} from "@perfectory/platform/member";
import {
  Alert,
  ChipGroup,
  MultilineTextField,
  RadioCards,
  type Range,
  RangeSlider,
  Stack,
  Text,
  TextField,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter, useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";
import { dealNoticeQuery, dealQuery, useChangeDeal, useDeals, useNewDeal } from "@/lib/data/deals";
import { type Area, areasQuery, isNamed, shortArea } from "@/lib/data/regions";
import { writeFind } from "@/lib/listings/address";
import { type ListingFilters, stopsOf } from "@/lib/listings/filters";
import { formatAreaRound } from "@/lib/listings/format";
import { CATEGORIES } from "@/lib/listings/schema";
import { ROUTES } from "@/lib/routes";
import { useMapStore } from "@/stores/map";
import { useTold } from "@/stores/told";
import { useBetween } from "../find/between";
import { useWayOut } from "../me/way-out";
import { Named } from "../sell/steps";
import { areRead, Before } from "./before";
import { useDealing } from "./dealing";
import { Flow, type Question, useAt } from "./flow";
import { Firm, Money, MoneyLine, Who } from "./terms";

const PURPOSES = ["own_use", "rental_income", "development", "undecided"] as const;
type Category = (typeof CATEGORIES)[number];
export const NOTE_MAX = 500;

/** 찾는 것. 조건의 빈 칸은 「전체」예요. */
type Want = {
  readonly purpose: DealPurpose | null;
  readonly regions: readonly string[];
  readonly categories: readonly Category[];
  readonly price: Range;
  readonly land: Range;
  readonly building: Range;
  readonly note: string;
};
const BLANK: Want = {
  purpose: null,
  regions: [],
  categories: [],
  price: {},
  land: {},
  building: {},
  note: "",
};

const rangeOf = (min: number | null | undefined, max: number | null | undefined): Range => ({
  ...(min != null && { min }),
  ...(max != null && { max }),
});

const wantOf = ({ request, note }: DealRequestDetail): Want => {
  const { purpose, conditions: of } = request;
  return {
    purpose,
    regions: of.regions ?? [],
    categories: of.categories ?? [],
    price: rangeOf(of.price_min_krw, of.price_max_krw),
    land: rangeOf(of.land_area_min_m2, of.land_area_max_m2),
    building: rangeOf(of.building_area_min_m2, of.building_area_max_m2),
    note: note ?? "",
  };
};

/** 토지만 찾으면 건물은 묻지 않아요. */
const noBuilding = (categories: readonly Category[]) => String(categories) === "land";

const conditionsOf = ({ regions, categories, price, land, building }: Want): DealConditions => ({
  regions: [...regions],
  categories: [...categories],
  price_min_krw: price.min ?? null,
  price_max_krw: price.max ?? null,
  land_area_min_m2: land.min ?? null,
  land_area_max_m2: land.max ?? null,
  ...(!noBuilding(categories) && {
    building_area_min_m2: building.min ?? null,
    building_area_max_m2: building.max ?? null,
  }),
});

/** 의뢰의 조건으로 거른 지도. 지역은 지도가 서 있는 자리라 거르지 않아요. */
export function mapOf(of: DealConditions): string {
  const range = (name: string, min?: number | null, max?: number | null): ListingFilters =>
    min == null && max == null ? {} : { [name]: [min ?? undefined, max ?? undefined] };
  const filters: ListingFilters = {
    deal_type: ["sale"],
    ...(of.categories?.length && { category: of.categories }),
    ...range("sale_price_krw", of.price_min_krw, of.price_max_krw),
    ...range("area_m2", of.land_area_min_m2, of.land_area_max_m2),
    ...range("floor_area_m2", of.building_area_min_m2, of.building_area_max_m2),
  };
  return `${ROUTES.listings.index}?${writeFind(new URLSearchParams(), { filters })}`;
}

export const isOpenBuy = ({ side, status }: DealRequest): boolean =>
  side === "buy" && (status === "received" || status === "working");

/**
 * 공장 찾기 도움받기(`/me/help`). 찾고 있는 의뢰가 있으면 그 의뢰를 보여요. `?more` 는 하나 더, `?edit=` 는 그
 * 의뢰를 고치기, `?like=` 는 끝난 의뢰의 조건으로 새로 의뢰하기예요.
 */
export function Help(): React.ReactElement {
  const t = useTranslations("deals.help");
  const router = useRouter();
  const asked = useSearchParams();
  const way = useWayOut(undefined, ROUTES.listings.index);
  const edit = asked.get("edit");
  const from = edit ?? asked.get("like");
  const fresh = from === null && !asked.has("more");
  const notice = useQuery(dealNoticeQuery());
  const base = useQuery({ ...dealQuery(from ?? ""), enabled: from !== null });
  const deals = useDeals(fresh);
  // 들어올 때 한 번만 봐요: 방금 보낸 의뢰로 끌려가지 않아요.
  const [there, setThere] = useState<string | null>();
  if (there === undefined && deals.data) {
    setThere(deals.data.pages.flatMap(({ items }) => items).find(isOpenBuy)?.request_id ?? null);
  }
  useEffect(() => {
    if (there) router.replace(ROUTES.me.deal(there) as Route);
  }, [there, router]);

  const reads = [...(fresh ? [deals] : []), ...(from === null ? [] : [base])];
  const { data } = base;
  if (!notice.data || !areRead(reads) || there || (from !== null && !data)) {
    return (
      <Before title={t("title")} way={way} notice={notice} reads={reads} going={Boolean(there)} />
    );
  }
  return (
    <Ask
      key={from ?? "new"}
      notice={notice.data}
      {...(data && { want: wantOf(data) })}
      {...(edit && data && { editing: data.request })}
    />
  );
}

function Ask({
  notice,
  want = BLANK,
  editing,
}: {
  readonly notice: DealNotice;
  /** 채워 둔 답. 있으면 확인부터 보여요. */
  readonly want?: Want;
  readonly editing?: DealRequest;
}) {
  const t = useTranslations("deals.help");
  const deals = useTranslations("deals");
  const words = useTranslations("listings");
  const router = useRouter();
  const [now, setNow] = useState(want);
  const [at, onAt] = useAt<"why" | "where" | "what" | "note">(want === BLANK ? "why" : "check");
  const set = (to: Partial<Want>) => setNow((before) => ({ ...before, ...to }));
  const way = useWayOut(
    undefined,
    editing ? ROUTES.me.deal(editing.request_id) : ROUTES.listings.index,
  );
  const pyeong = useMapStore((state) => state.pyeong);
  const between = useBetween();
  const area = (value: number) => formatAreaRound(value, pyeong);
  const { purpose, regions, categories, price, land, building, note } = now;
  const said = (range: Range, say: (value: number) => string) =>
    between([range.min, range.max], say);
  const areas = useQuery(areasQuery).data?.narrow;

  const conditions = conditionsOf(now);
  const body = { purpose: purpose ?? "undecided", conditions, note: note.trim() || null };
  const add = useNewDeal();
  const change = useChangeDeal();
  const dealing = useDealing(
    notice,
    (notice_version) =>
      editing
        ? change.mutateAsync({ of: editing, body })
        : add.mutateAsync({ ...body, notice_version }),
    ({ request: { request_id } }) => {
      if (editing) return router.push(ROUTES.me.deal(request_id) as Route);
      useTold.setState({ deal: request_id });
      router.push(mapOf(conditions) as Route);
    },
  );

  const sizes = [
    [land, "land"],
    ...(noBuilding(categories) ? [] : [[building, "building"] as const]),
  ] as const;
  const questions: readonly Question<"why" | "where" | "what" | "note">[] = [
    {
      id: "why",
      name: deals("row.why"),
      title: t("why.title"),
      said: purpose ? deals(`purpose.${purpose}`) : "",
      body: (
        <RadioCards
          label={deals("row.why")}
          value={PURPOSES.find((each) => each === purpose)}
          onChange={(to) =>
            set({ purpose: to, ...(to === "development" && { categories: ["land"] }) })
          }
          items={PURPOSES.map((value) => ({
            value,
            label: deals(`purpose.${value}`),
            note: t(`why.${value}`),
          }))}
          {...(!purpose && { check: t("why.lack") })}
        />
      ),
    },
    {
      id: "where",
      name: deals("row.regions"),
      title: t("where.title"),
      description: t("where.what"),
      said: regions
        .flatMap((code) => areas?.find((each) => each.code === code) ?? [])
        .map(shortArea)
        .join(", "),
      body: <Regions value={regions} onChange={(to) => set({ regions: to })} />,
    },
    {
      id: "what",
      name: t("what.name"),
      title: t("what.title"),
      description: t("what.what"),
      said:
        [
          categories.map((each) => words(`values.Category.${each}`)).join(", "),
          said(price, formatPriceShort),
        ]
          .filter(Boolean)
          .join(" · ") || t("all"),
      note: sizes
        .map(([range, name]) => [name, said(range, area)] as const)
        .filter(([, range]) => range)
        .map(([name, range]) => t(`what.${name}`, { range }))
        .join(" · "),
      body: (
        <Stack gap="24">
          <Named name={deals("row.kinds")}>
            <ChipGroup
              label={deals("row.kinds")}
              options={CATEGORIES.map((value) => ({
                value,
                label: words(`values.Category.${value}`),
              }))}
              value={[...categories]}
              onChange={(to) => set({ categories: to })}
            />
          </Named>
          <Stack>
            <RangeSlider
              label={deals("row.price")}
              stops={stopsOf("sale_price_krw")}
              value={price}
              onChange={(to) => set({ price: to })}
              say={formatPriceShort}
            />
            <RangeSlider
              label={deals("row.land")}
              stops={stopsOf("area_m2")}
              value={land}
              onChange={(to) => set({ land: to })}
              say={area}
            />
            {!noBuilding(categories) && (
              <RangeSlider
                label={deals("row.building")}
                stops={stopsOf("floor_area_m2")}
                value={building}
                onChange={(to) => set({ building: to })}
                say={area}
              />
            )}
          </Stack>
        </Stack>
      ),
    },
    {
      id: "note",
      name: deals("row.note"),
      title: t("note.title"),
      description: deals("flow.note.what"),
      said: note.trim(),
      spare: true,
      body: (
        <MultilineTextField
          label={deals("flow.note.label")}
          help={t("note.help")}
          value={note}
          maxLength={NOTE_MAX}
          onChange={(to) => set({ note: to })}
        />
      ),
    },
  ];
  const { agree, unverified, refused, submit, busy, ask } = dealing;
  const doing = editing ? "Edit" : "";
  return (
    <Flow
      title={editing ? deals("flow.editing") : t("title")}
      way={way}
      questions={questions}
      at={at}
      onAt={onAt}
      check={{
        title: deals(`flow.check${doing}`),
        description: t("check"),
        note: refused ?? <MoneyLine of="buy" fee={notice.fee_percent} />,
        body: (
          <>
            <Money of="buy" fee={notice.fee_percent} />
            <Named name={deals("who.title")}>
              <Who asks />
            </Named>
            <Firm of={notice.brokerage} />
            {agree}
          </>
        ),
      }}
      submit={deals(unverified ? "flow.verify" : `flow.send${doing}`)}
      onSubmit={submit}
      busy={busy}
      ask={ask}
    />
  );
}

/** 한 번에 보이는 지역의 수. */
const FOUND = 30;

/** 시·군·구를 이름으로 찾아 골라요. 고른 것은 늘 보여요. */
function Regions({
  value,
  onChange,
}: {
  readonly value: readonly string[];
  readonly onChange: (codes: string[]) => void;
}): React.ReactElement {
  const t = useTranslations("deals.help.where");
  const name = useTranslations("deals.row")("regions");
  const [text, setText] = useState("");
  const read = useQuery(areasQuery);
  const areas = read.data?.narrow ?? [];
  const asked = text.trim().replace(/\s+/g, " ");
  const on = areas.filter(({ code }) => value.includes(code));
  const found = asked
    ? areas.filter((each) => !value.includes(each.code) && isNamed(each, asked))
    : [];
  // 「고성군」처럼 두 도에 있는 이름은 도까지 적어요.
  const label = (area: Area) => {
    const short = shortArea(area);
    return areas.filter((each) => shortArea(each) === short).length > 1 ? area.full_name : short;
  };
  const lack = asked && read.data ? t(found.length > 0 ? "pick" : "none") : t("type");
  return (
    <Stack gap="16">
      <TextField
        size="l"
        label={t("find")}
        help={t("help")}
        value={text}
        onChange={setText}
        {...(value.length === 0 && { check: lack })}
      />
      {read.isError && (
        <Alert color="red" icon="warning">
          {t("failed")}
        </Alert>
      )}
      {on.length + found.length > 0 && (
        <ChipGroup
          label={name}
          options={[...on, ...found.slice(0, FOUND)].map((each) => ({
            value: each.code,
            label: label(each),
          }))}
          value={[...value]}
          onChange={(codes) => {
            onChange(codes);
            setText("");
          }}
        />
      )}
      {found.length > FOUND && (
        <Text typography="caption" color="tertiary">
          {t("more")}
        </Text>
      )}
    </Stack>
  );
}
