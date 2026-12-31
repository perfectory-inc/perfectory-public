/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPriceShort } from "@perfectory/korean";
import type {
  DealConditions,
  DealNotice,
  DealPurpose,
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
import { useRouter } from "next/navigation";
import { useState } from "react";
import * as z from "zod/mini";
import { useChangeDeal, useNewDeal } from "@/lib/data/deals";
import { type Area, areasQuery, isNamed, shortArea } from "@/lib/data/regions";
import dealsWords from "@/lib/i18n/messages/deals.ko.json";
import dealsAskWords from "@/lib/i18n/messages/deals-ask.ko.json";
import dealsTermsWords from "@/lib/i18n/messages/deals-terms.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { leftIn } from "@/lib/kept";
import { stopsOf } from "@/lib/listings/filters";
import { formatAreaRound } from "@/lib/listings/format";
import { CATEGORIES } from "@/lib/listings/schema";
import { listingWords } from "@/lib/listings/words";
import { ROUTES } from "@/lib/routes";
import { useMapStore } from "@/stores/map";
import { useTold } from "@/stores/told";
import { useBetween } from "../find/between";
import { useWayOut } from "../me/way-out";
import { Named } from "../sell/named";
import { Resume } from "../sell/resume";
import { mapOf } from "./conditions";
import { useDealing } from "./dealing";
import { type DealDraft, readDeal, useDealDraft } from "./draft";
import { Dropped, Flow, NOTE_MAX, type Question, SaidSoFar, useLeftWords } from "./flow";
import { Firm, Money, MoneyLine, Who } from "./terms";

const useTranslations = translationsFrom(dealsWords, dealsAskWords, dealsTermsWords, listingWords);

const PURPOSES = ["own_use", "rental_income", "development", "undecided"] as const;
type Category = (typeof CATEGORIES)[number];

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

type Id = "why" | "where" | "what" | "note";
type Draft = DealDraft<Want, Id>;
const IDS = ["why", "where", "what", "note"] as const;

const range = z.pipe(
  z.catch(z.partial(z.object({ min: z.number(), max: z.number() })), {}),
  z.transform(({ min, max }) => rangeOf(min, max)),
);
const kept = z.object({
  purpose: z.catch(z.nullable(z.enum(PURPOSES)), null),
  regions: z.catch(z.array(z.string()), []),
  categories: z.catch(z.array(z.enum(CATEGORIES)), []),
  price: range,
  land: range,
  building: range,
  note: z.catch(z.string(), ""),
});
const lacking = ({ purpose, regions }: Want): Id | undefined => {
  if (purpose === null) return "why";
  return regions.length === 0 ? "where" : undefined;
};
const readBuy = (text: string | null): Draft | null => readDeal(text, kept, IDS, lacking);

type Asks = {
  /** 적는 회원의 번호. */
  readonly member: string;
  readonly notice: DealNotice;
  /** 답을 채워 둘 의뢰: 고치거나, 같은 조건으로 다시 맡겨요. */
  readonly from: DealRequestDetail | null | undefined;
  readonly editing: boolean;
};

/** 무엇을 찾는지 묻는 것들. 새 의뢰를 적다가 창을 닫았으면 이어서 적을지 먼저 물어요. */
export function Ask(asks: Asks): React.ReactElement {
  const t = useTranslations("deals.help");
  const { member, from, editing } = asks;
  const words = useLeftWords();
  const way = useWayOut(undefined, ROUTES.listings.index);
  const which = from ? `${editing}:${from.request.request_id}:${from.request.version}` : "new";
  const name = `gongzzang:deal:buy:${member}:${which}`;
  return (
    <Resume
      name={name}
      find={() => {
        const left = from ? null : leftIn(name, readBuy);
        return left?.said.purpose ? left : null;
      }}
      title={t("title")}
      way={way}
      words={words}
      said={(left) => <Left of={left} />}
    >
      {(left) => <Questions {...asks} name={name} left={left} />}
    </Resume>
  );
}

const nothing = () => {};

function Left({ of: { said, on, dropped } }: { readonly of: Draft }) {
  return (
    <>
      <SaidSoFar questions={useQuestions(said, nothing)} on={on} />
      {dropped && <Dropped />}
    </>
  );
}

function Questions({
  notice,
  from,
  editing: edits,
  name,
  left,
}: Asks & { readonly name: string; readonly left: Draft | undefined }) {
  const t = useTranslations("deals.help");
  const deals = useTranslations("deals");
  const router = useRouter();
  const editing = edits ? from?.request : undefined;
  const {
    said: now,
    on,
    dropped,
    set,
    onAt,
    forget,
  } = useDealDraft<Want, Id>(name, {
    read: readBuy,
    // 채워 둔 답이 있으면 확인부터 보여요.
    start: () =>
      left ?? {
        said: from ? wantOf(from) : BLANK,
        on: { id: from ? "check" : "why", fixing: false },
      },
    lasts: !from,
  });
  const way = useWayOut(
    undefined,
    editing ? ROUTES.me.deal(editing.request_id) : ROUTES.listings.index,
  );
  const { purpose, note } = now;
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
      forget();
      if (editing) return router.push(ROUTES.me.deal(request_id) as Route);
      useTold.setState({ deal: request_id });
      router.push(mapOf(conditions) as Route);
    },
  );

  const questions = useQuestions(now, set, dropped);
  const { agree, unverified, refused, submit, busy, ask } = dealing;
  const doing = editing ? "Edit" : "";
  return (
    <Flow
      title={editing ? deals("flow.editing") : t("title")}
      way={way}
      questions={questions}
      at={on}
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

/** 찾는 것을 묻는 네 물음과, `now` 에 적은 답. */
function useQuestions(
  now: Want,
  set: (to: (was: Want) => Partial<Want>) => void,
  dropped = false,
): readonly Question<Id>[] {
  const t = useTranslations("deals.help");
  const deals = useTranslations("deals");
  const words = useTranslations("listings");
  const pyeong = useMapStore((state) => state.pyeong);
  const between = useBetween();
  const area = (value: number) => formatAreaRound(value, pyeong);
  const { purpose, regions, categories, price, land, building, note } = now;
  const said = (range: Range, say: (value: number) => string) =>
    between([range.min, range.max], say);
  const areas = useQuery(areasQuery).data?.narrow;
  const sizes = [
    [land, "land"],
    ...(noBuilding(categories) ? [] : [[building, "building"] as const]),
  ] as const;
  return [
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
            set(() => ({ purpose: to, ...(to === "development" && { categories: ["land"] }) }))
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
      body: <Regions value={regions} onChange={(to) => set(() => ({ regions: to }))} />,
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
              onChange={(to) => set(() => ({ categories: to }))}
            />
          </Named>
          <Stack>
            <RangeSlider
              label={deals("row.price")}
              stops={stopsOf("sale_price_krw")}
              value={price}
              onChange={(to) => set(() => ({ price: to }))}
              say={formatPriceShort}
            />
            <RangeSlider
              label={deals("row.land")}
              stops={stopsOf("area_m2")}
              value={land}
              onChange={(to) => set(() => ({ land: to }))}
              say={area}
            />
            {!noBuilding(categories) && (
              <RangeSlider
                label={deals("row.building")}
                stops={stopsOf("floor_area_m2")}
                value={building}
                onChange={(to) => set(() => ({ building: to }))}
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
        <>
          {dropped && <Dropped />}
          <MultilineTextField
            label={deals("flow.note.label")}
            help={t("note.help")}
            value={note}
            maxLength={NOTE_MAX}
            onChange={(to) => set(() => ({ note: to }))}
          />
        </>
      ),
    },
  ];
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
