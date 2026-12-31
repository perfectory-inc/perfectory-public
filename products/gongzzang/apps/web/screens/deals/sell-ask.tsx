/** @jsxImportSource @perfectory/ui */
"use client";

import { formatDay, formatPriceKrw } from "@perfectory/korean";
import type {
  DealConditions,
  DealNotice,
  DealRequest,
  DealRequestDetail,
} from "@perfectory/platform/member";
import {
  Alert,
  AmountField,
  DatePicker,
  MultilineTextField,
  RadioCards,
  Stack,
  Stepper,
  Text,
} from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { type QueryClient, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import * as z from "zod/mini";
import { parcelBuildingSitesQuery } from "@/features/parcel";
import { dongQuery, parcelAddress } from "@/lib/api/parcels";
import { useAddresses } from "@/lib/api/use-addresses";
import { useAside } from "@/lib/aside";
import { useChangeDeal, useNewDeal } from "@/lib/data/deals";
import { leftIn } from "@/lib/kept";
import { BLANK as NOTHING_SAID } from "@/lib/listings/answers";
import { keptAnswers } from "@/lib/listings/draft";
import { landOf } from "@/lib/listings/land";
import type { MyListing } from "@/lib/listings/mutations";
import { kindOf } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { lotOf } from "@/lib/listings/said";
import { type Answers, CATEGORIES, ofCategory, type Place } from "@/lib/listings/schema";
import { parcelPlaceQuery, placeOf } from "@/lib/parcels/place";
import { ROUTES } from "@/lib/routes";
import { useSellOut, useWayOut } from "../me/way-out";
import { AddressStep } from "../sell/address-step";
import { Named } from "../sell/named";
import { Resume } from "../sell/resume";
import { useDealing } from "./dealing";
import { type DealDraft, readDeal, useDealDraft } from "./draft";
import { Dropped, Flow, NOTE_MAX, type Question, SaidSoFar, useLeftWords } from "./flow";
import { Firm, Money, MoneyLine, Who } from "./terms";

const CATEGORY_ICONS = { factory: "factory", warehouse: "dock", land: "area" } as const;
const HOWS = ["plain", "leaseback"] as const;
type How = (typeof HOWS)[number];
const NEW = "new";
type Step = "which" | "address" | "how" | "price" | "note";

/** 파는 것. 올린 매물이면 맡길 곳과 할 말만 있어요. */
type Give = {
  /** 맡길 내 매물의 번호, 또는 아직 올리지 않은 공장. */
  readonly which: string | null;
  readonly answers: Answers;
  readonly how: How | null;
  readonly leave?: string | undefined;
  readonly deposit?: number | undefined;
  readonly rent?: number | undefined;
  readonly note: string;
};
const BLANK: Give = {
  which: null,
  answers: { ...NOTHING_SAID, deal_type: "sale" },
  how: null,
  note: "",
};

function giveOf({ request, note }: DealRequestDetail): Give {
  const { listing_id, purpose, conditions } = request;
  const { site, leaseback } = conditions;
  return {
    which: listing_id ?? NEW,
    answers: {
      ...BLANK.answers,
      category: site?.category ?? null,
      sale_price_krw: site?.price_krw ?? null,
    },
    how: purpose === "leaseback" ? "leaseback" : "plain",
    leave: leaseback?.leave_on ?? undefined,
    deposit: leaseback?.deposit_krw ?? undefined,
    rent: leaseback?.monthly_rent_krw ?? undefined,
    note: note ?? "",
  };
}

/** 채워 둔 답: 그 의뢰의 것이나, 맡기려고 온 매물 하나. */
const startOf = (deal: DealRequestDetail | null | undefined, held: MyListing | undefined) => {
  if (deal) return { give: giveOf(deal), before: deal.request };
  return { give: held ? { ...BLANK, which: held.listing.listing_id } : BLANK, before: undefined };
};

/** 한 의뢰에 적는 필지의 수. */
const PLACES_MAX = 100;

/** 고른 땅의 장소 번호들과, 산업단지 안인지. 그 땅의 건물이 함께 딛고 선 필지도 들어가요. */
async function groundOf(client: QueryClient, { places, category }: Answers) {
  const read = await Promise.all(
    places.map(async ({ pnu }) => {
      const place = await placeOf(client, pnu);
      const sites =
        category === "land" ? undefined : await client.fetchQuery(parcelBuildingSitesQuery(pnu));
      return { pnu, place_id: place.place_id, area_m2: undefined, place, sites };
    }),
  );
  const ids = [
    ...read.map(({ place_id }) => place_id),
    ...landOf(read).others.flatMap(({ place_id }) => place_id ?? []),
  ];
  return {
    place_ids: [...new Set(ids)].slice(0, PLACES_MAX),
    inside: read[0]?.place.enclosing_complex_id ? ("yes" as const) : ("no" as const),
  };
}

/** 고른 땅의 지번 주소. 동네 이름을 못 읽으면 보내지 않아요: 지번만으로는 어느 땅인지 몰라요. */
async function addressOf(client: QueryClient, { pnu, label }: Place, mountain: string) {
  const dong = await client.fetchQuery(dongQuery(pnu)).catch((error: unknown) => {
    if (label) return null;
    throw error;
  });
  return (!dong && label) || parcelAddress(pnu, dong?.full_name, mountain);
}

/** 토지는 팔고 나서 빌려 쓰지 않아요. */
const howOf = ({ answers, how }: Give): How | null => (answers.category === "land" ? "plain" : how);

/** 올리지 않은 공장의 조건. 고치는 의뢰의 주소는 그대로예요. */
async function siteOf(
  client: QueryClient,
  give: Give,
  mountain: string,
  before: DealConditions | undefined,
): Promise<DealConditions> {
  const { answers, leave, deposit, rent } = give;
  const {
    category,
    sale_price_krw,
    places: [first],
  } = answers;
  if (!category) return {};
  const inside = before?.complex?.inside ?? "unknown";
  const ground = before?.site
    ? { place_ids: before.site.place_ids, inside }
    : await groundOf(client, answers);
  const address = before?.site?.address ?? (first ? await addressOf(client, first, mountain) : "");
  return {
    site: { address, category, place_ids: ground.place_ids, price_krw: sale_price_krw },
    complex: { ...before?.complex, inside: ground.inside },
    ...(howOf(give) === "leaseback" && {
      leaseback: {
        leave_on: leave ?? null,
        deposit_krw: deposit ?? null,
        monthly_rent_krw: rent ?? null,
      },
    }),
  };
}

const IDS = ["which", "address", "how", "price", "note"] as const;
type Draft = DealDraft<Give, Step>;

const amount = z.catch(z.optional(z.number()), undefined);
const kept = z.object({
  which: z.catch(z.nullable(z.string()), null),
  answers: keptAnswers,
  how: z.catch(z.nullable(z.enum(HOWS)), null),
  leave: z.catch(z.optional(z.string()), undefined),
  deposit: amount,
  rent: amount,
  note: z.catch(z.string(), ""),
});

/** 아직 답하지 않은 첫 물음. 그사이 없어진 매물은 다시 골라요. */
function lacking(give: Give, mine: readonly MyListing[]): Step | undefined {
  const { which, answers, leave } = give;
  if (mine.some(({ listing }) => listing.listing_id === which)) return undefined;
  if (mine.length > 0 && which !== NEW) return "which";
  if (answers.places.length === 0) return "address";
  const how = howOf(give);
  return answers.category && how && (how === "plain" || leave) ? undefined : "how";
}

type Asked = { readonly give: Give; readonly set: (to: (was: Give) => Partial<Give>) => void };

type Asks = {
  /** 적는 회원의 번호. */
  readonly member: string;
  readonly notice: DealNotice;
  /** 고를 수 있는 내 매물, 또는 이 의뢰의 매물. */
  readonly mine: readonly MyListing[];
  /** 고치거나 다시 맡기는 의뢰. 주소는 그대로예요. */
  readonly deal: DealRequestDetail | null | undefined;
  /** 맡기려고 온 매물. */
  readonly held: MyListing | undefined;
  readonly editing: boolean;
};

/** 중개를 맡길 때 묻는 것들. 새 의뢰를 적다가 창을 닫았으면 이어서 적을지 먼저 물어요. */
export function Ask(asks: Asks): React.ReactElement {
  const t = useTranslations("deals.agent");
  const { member, mine, deal, held, editing } = asks;
  const words = useLeftWords();
  const way = useSellOut();
  const { request } = deal ?? {};
  const filled = request ? `${editing}:${request.request_id}:${request.version}` : undefined;
  const name = `gongzzang:deal:sell:${member}:${filled ?? held?.listing.listing_id ?? "new"}`;
  // 고치는 의뢰의 주소와 매물은 의뢰에 있어서, 여기서 빈 것으로 보지 않아요.
  const read = (text: string | null) =>
    readDeal(text, kept, IDS, (give) => (request ? undefined : lacking(give, mine)));
  return (
    <Resume
      name={name}
      find={() => {
        const left = request ? null : leftIn(name, read);
        if (!left) return null;
        const { which, answers, note } = left.said;
        // 맡기려고 온 매물은 답이 채워져 있어서, 적은 것은 할 말뿐이에요.
        const said = held ? note || left.dropped : which || answers.places.length > 0;
        return said ? left : null;
      }}
      title={t("title")}
      way={way}
      words={words}
      said={(left) => <Left of={left} mine={mine} />}
    >
      {(left) => <Questions {...asks} name={name} read={read} left={left} />}
    </Resume>
  );
}

const nothing = () => {};

function Left({
  of: { said, on, dropped },
  mine,
}: {
  readonly of: Draft;
  readonly mine: readonly MyListing[];
}) {
  const held = mine.find(({ listing }) => listing.listing_id === said.which);
  const [address = ""] = useAddresses(said.answers.places);
  const asked = { give: said, set: nothing, dropped: false };
  return (
    <>
      <SaidSoFar questions={useSteps(asked, mine, held, address, undefined)} on={on} />
      {dropped && <Dropped />}
    </>
  );
}

function Questions({
  notice,
  mine,
  deal,
  held: given,
  editing,
  name,
  read,
  left,
}: Asks & {
  readonly name: string;
  readonly read: (text: string | null) => Draft | null;
  readonly left: Draft | undefined;
}) {
  const t = useTranslations("deals.agent");
  const deals = useTranslations("deals");
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const router = useRouter();
  const client = useQueryClient();
  // 채워 둔 답이 있으면 확인부터 보여요.
  const { give: start, before } = startOf(deal, given);
  const first = mine.length > 0 ? "which" : "address";
  const {
    said: give,
    on,
    dropped = false,
    set,
    onAt,
    forget,
  } = useDealDraft<Give, Step>(name, {
    read,
    start: () =>
      left ?? { said: start, on: { id: start === BLANK ? first : "check", fixing: false } },
    lasts: before === undefined,
  });
  const out = useSellOut();
  const back = useWayOut(undefined, ROUTES.me.deal(before?.request_id ?? ""));
  const way = editing && before ? back : out;
  const { places } = give.answers;
  const held = mine.find(({ listing }) => listing.listing_id === give.which);
  const picked = useAddresses(places);
  const address = before?.conditions.site?.address ?? picked[0] ?? "";
  const add = useNewDeal();
  const change = useChangeDeal();
  const dealing = useDealing(
    notice,
    async (notice_version) => {
      const how = held ? held.listing.leaseback && "leaseback" : howOf(give);
      const body = {
        purpose: how || "plain",
        conditions: held ? {} : await siteOf(client, give, mountain, before?.conditions),
        note: give.note.trim() || null,
      };
      return editing && before
        ? change.mutateAsync({ of: before, body })
        : add.mutateAsync({
            ...body,
            notice_version,
            listing_id: held?.listing.listing_id ?? null,
          });
    },
    ({ request }) => {
      forget();
      router.push(ROUTES.me.deal(request.request_id) as Route);
    },
  );
  const steps = useSteps({ give, set, dropped }, mine, held, address, before);
  const { unverified, refused, submit, busy, ask, agree } = dealing;
  // 중개 매물이 꼭 말할 것이 빠진 매물이면 그것부터 채우고 돌아와요.
  const fill =
    held && !before && held.state.missing.length > 0
      ? () => {
          forget();
          router.push(ROUTES.me.listingEdit(held.listing.listing_id, "advertised") as Route);
        }
      : undefined;
  const doing = editing ? "Edit" : "";
  const terms = notice.words.sell;
  return (
    <Flow
      title={editing ? deals("flow.editing") : t("title")}
      way={way}
      questions={steps}
      at={on}
      onAt={fill ? (to) => (to.id === "which" ? onAt(to) : fill()) : onAt}
      onMap={on.id === "address"}
      reset={String(places.length)}
      check={{
        title: deals(`flow.check${doing}`),
        description: t("check"),
        note: refused ?? <MoneyLine of={terms} />,
        body: (
          <>
            <Money of={terms} />
            <Next kept={held ? "Mine" : "New"} />
            <Named name={deals("who.title")}>
              <Who of={terms.seen_by} />
            </Named>
            <Firm of={notice.brokerage} />
            {agree}
          </>
        ),
      }}
      submit={deals(unverified ? "flow.verify" : `flow.send${doing}`)}
      onSubmit={fill ?? submit}
      busy={busy}
      ask={ask}
    />
  );
}

/** 이 의뢰에서 물을 것들. 올린 매물이면 맡길 곳과 할 말만 물어요. */
function useSteps(
  { dropped, ...asked }: Asked & { readonly dropped: boolean },
  mine: readonly MyListing[],
  held: MyListing | undefined,
  address: string,
  before: DealRequest | undefined,
): readonly Question<Step>[] {
  const t = useTranslations("deals.agent");
  const deals = useTranslations("deals");
  const words = useTranslations("listings.values");
  const { nameOf, saleOf } = useHeldWords();
  const { give, set } = asked;
  const { answers, which, leave, note } = give;
  const { places, category, sale_price_krw: price } = answers;
  const how = howOf(give);
  const pick: Question<Step> = {
    id: "which",
    name: t("which.name"),
    title: t("which.title"),
    description: t("which.what"),
    said: held ? nameOf(held) : which === NEW ? t("which.newSaid") : "",
    fixed: before !== undefined,
    ...(held && { note: saleOf(held) }),
    body: <Which {...asked} mine={mine} />,
  };
  const ofNew: readonly Question<Step>[] = [
    {
      id: "address",
      name: deals("row.address"),
      title: t("address.title"),
      description: t("address.what"),
      said: address,
      fixed: before !== undefined,
      ...(places.length > 1 && { note: t("address.more", { count: places.length - 1 }) }),
      body: (
        <AddressStep
          answers={answers}
          change={(to) =>
            set((was) => ({
              answers: typeof to === "function" ? to(was.answers) : { ...was.answers, ...to },
            }))
          }
        />
      ),
    },
    {
      id: "how",
      name: deals("row.how"),
      title: t("how.title"),
      said: [category && words(`Category.${category}`), how && deals(`purpose.${how}`)]
        .filter(Boolean)
        .join(" · "),
      ...(how === "leaseback" && leave && { note: t("how.till", { day: formatDay(leave) }) }),
      body: <HowStep {...asked} inComplex={before?.conditions.complex?.inside === "yes"} />,
    },
    {
      id: "price",
      name: deals("row.asked"),
      title: t("price.title"),
      description: t("price.what"),
      said: price ? formatPriceKrw(price) : "",
      spare: true,
      body: (
        <AmountField
          label={deals("row.asked")}
          value={price ?? undefined}
          onChange={(to) =>
            set((was) => ({ answers: { ...was.answers, sale_price_krw: to ?? null } }))
          }
          say={formatPriceKrw}
        />
      ),
    },
  ];
  return [
    ...(mine.length > 0 ? [pick] : []),
    ...(held ? [] : ofNew),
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

/** 내 매물을 부르는 말: 「가상동 315 공장」, 「매매 38억 5,000만」. */
function useHeldWords() {
  const words = useTranslations("listings.values");
  const priceOf = useDealPrice();
  return {
    nameOf: ({ listing, address }: MyListing) =>
      [address && lotOf(address), words(kindOf(listing))].filter(Boolean).join(" "),
    saleOf: ({ listing }: MyListing) => priceOf(listing),
  };
}

function Which({ give: { which }, set, mine }: Asked & { readonly mine: readonly MyListing[] }) {
  const t = useTranslations("deals.agent.which");
  const { nameOf, saleOf } = useHeldWords();
  return (
    <>
      <RadioCards
        label={t("label")}
        value={which ?? undefined}
        onChange={(to) => set(() => ({ which: to }))}
        items={[
          ...mine.map((each) => ({
            value: each.listing.listing_id,
            label: nameOf(each),
            note: t("shown", { price: saleOf(each) }),
            icon: CATEGORY_ICONS[each.listing.category ?? "factory"],
          })),
          { value: NEW, label: t("new"), note: t("newNote"), icon: "plus" as const },
        ]}
        {...(!which && { check: t("lack") })}
      />
      <Text typography="caption" color="tertiary">
        {t("wait")}
      </Text>
    </>
  );
}

function HowStep({ give, set, inComplex }: Asked & { readonly inComplex: boolean }) {
  const t = useTranslations("deals.agent.how");
  const deals = useTranslations("deals");
  const words = useTranslations("listings.values.Category");
  const { category } = give.answers;
  const how = howOf(give);
  const hows = category === "land" ? (["plain"] as const) : HOWS;
  return (
    <Stack gap="24">
      <Named name={deals("row.kinds")}>
        <RadioCards
          row
          label={deals("row.kinds")}
          value={category ?? undefined}
          onChange={(to) => set((was) => ({ answers: ofCategory(was.answers, to) }))}
          items={CATEGORIES.map((value) => ({
            value,
            label: words(value),
            icon: CATEGORY_ICONS[value],
          }))}
          {...(!category && { check: t("kindLack") })}
        />
      </Named>
      <Named name={deals("row.how")}>
        <RadioCards
          label={deals("row.how")}
          value={how ?? undefined}
          onChange={(to) => set(() => ({ how: to }))}
          items={hows.map((value) => ({
            value,
            label: deals(`purpose.${value}`),
            ...(value === "leaseback" && { note: t("leaseback") }),
          }))}
          {...(!how && { check: t("lack") })}
        />
      </Named>
      {how === "leaseback" && <Leaseback give={give} set={set} inComplex={inComplex} />}
    </Stack>
  );
}

/** 팔고 얼마 동안 빌려 쓰는지. */
function Leaseback({ give, set, inComplex }: Asked & { readonly inComplex: boolean }) {
  const t = useTranslations("deals.agent.how");
  const row = useTranslations("deals.row");
  const { leave, deposit, rent, answers } = give;
  const pnu = answers.places[0]?.pnu ?? "";
  const place = useAside(useRead(pnu === "" ? null : parcelPlaceQuery(pnu)), "place");
  return (
    <>
      <Named name={t("until")}>
        <DatePicker
          size="m"
          label={row("leave")}
          value={leave}
          onChange={(to) => set(() => ({ leave: to }))}
          {...(!leave && { check: t("leaveLack") })}
        />
      </Named>
      <AmountField
        label={row("deposit")}
        value={deposit}
        onChange={(to) => set(() => ({ deposit: to }))}
        say={formatPriceKrw}
      />
      <AmountField
        label={row("rent")}
        value={rent}
        onChange={(to) => set(() => ({ rent: to }))}
        say={formatPriceKrw}
      />
      {(inComplex || place?.enclosing_complex_id) && <Alert>{t("complex")}</Alert>}
    </>
  );
}

/** 맡긴 뒤에 일어나는 일. */
function Next({ kept }: { readonly kept: "Mine" | "New" }) {
  const t = useTranslations("deals.agent.next");
  return (
    <Named name={t("name")}>
      <Stepper
        current={0}
        steps={[
          { title: t("ask"), note: t(`ask${kept}`) },
          { title: t("sign"), note: t("signNote") },
          { title: t(`hand${kept}`), note: t(`hand${kept}Note`) },
          { title: t("sell") },
        ]}
      />
    </Named>
  );
}
