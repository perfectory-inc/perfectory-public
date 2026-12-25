/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPriceKrw } from "@perfectory/korean";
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
import { type QueryClient, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter, useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";
import { parcelBuildingSitesQuery, parcelPlaceQuery } from "@/features/parcel";
import { useAddresses } from "@/lib/api/use-addresses";
import { formatDay } from "@/lib/data/business";
import { dealNoticeQuery, dealQuery, useChangeDeal, useNewDeal } from "@/lib/data/deals";
import { BLANK as NOTHING_SAID } from "@/lib/listings/answers";
import { landOf } from "@/lib/listings/land";
import { fetchNewestListing, type MyListing, newestListingKey } from "@/lib/listings/mutations";
import { kindOf } from "@/lib/listings/platform";
import { useListingPrice } from "@/lib/listings/price";
import { type Answers, CATEGORIES, ofCategory } from "@/lib/listings/schema";
import { ROUTES } from "@/lib/routes";
import { lotOf } from "../find/listing-card";
import { useSellOut, useWayOut } from "../me/way-out";
import { AddressStep } from "../sell/address-step";
import { Named } from "../sell/steps";
import { useMyListings } from "../sell/use-my-listings";
import { areRead, Before } from "./before";
import { NOTE_MAX } from "./buy";
import { useDealing } from "./dealing";
import { isEntrustable } from "./entrustable";
import { Flow, type Question, useAt } from "./flow";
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
  readonly leave: string | undefined;
  readonly deposit: number | undefined;
  readonly rent: number | undefined;
  readonly note: string;
};
const BLANK: Give = {
  which: null,
  answers: { ...NOTHING_SAID, deal_type: "sale" },
  how: null,
  leave: undefined,
  deposit: undefined,
  rent: undefined,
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

const heldQuery = (id: string) => ({
  queryKey: newestListingKey(id),
  queryFn: () => fetchNewestListing(id),
});

/**
 * 중개 맡기기(`/me/agent`). `?listing=` 은 맡길 내 매물, `?edit=` 는 그 의뢰를 고치기, `?like=` 는 끝난 의뢰의
 * 답으로 다시 맡기기예요.
 */
export function Agent(): React.ReactElement {
  const t = useTranslations("deals.agent");
  const asked = useSearchParams();
  const way = useSellOut();
  const edit = asked.get("edit");
  const from = edit ?? asked.get("like");
  const given = asked.get("listing");
  const notice = useQuery(dealNoticeQuery());
  const base = useQuery({ ...dealQuery(from ?? ""), enabled: from !== null });
  const mine = useMyListings("own", from === null);
  const { hasNextPage, isFetching, isError, fetchNextPage } = mine;
  // 고를 수 있는 매물을 모두 보여야 해서 끝까지 읽어요.
  useEffect(() => {
    if (hasNextPage && !isFetching && !isError) void fetchNextPage();
  }, [hasNextPage, isFetching, isError, fetchNextPage]);
  const id = base.data?.request.listing_id ?? given;
  const one = useQuery({ ...heldQuery(id ?? ""), enabled: id !== null });

  const more = hasNextPage && !isError;
  const reads = [from === null ? mine : base, ...(id === null ? [] : [one])];
  if (!notice.data || !areRead(reads) || more || (from !== null && !base.data)) {
    return <Before title={t("title")} way={way} notice={notice} reads={reads} going={more} />;
  }
  const held = one.data ? [one.data] : [];
  const all = mine.data?.pages.flatMap(({ items }) => items).filter(isEntrustable) ?? [];
  return (
    <Ask
      key={`${from}:${given}`}
      notice={notice.data}
      mine={from === null ? all : held}
      {...startOf(base.data, held.find(isEntrustable))}
      editing={edit !== null}
    />
  );
}

/** 채워 둔 답: 그 의뢰의 것이나, 맡기려고 온 매물 하나. */
const startOf = (deal: DealRequestDetail | null | undefined, held: MyListing | undefined) => {
  if (deal) return { give: giveOf(deal), before: deal.request };
  return held && { give: { ...BLANK, which: held.listing.listing_id } };
};

/** 한 의뢰에 적는 필지의 수. */
const PLACES_MAX = 100;

/** 고른 땅의 장소 번호들과, 산업단지 안인지. 그 땅의 건물이 함께 딛고 선 필지도 들어가요. */
async function groundOf(client: QueryClient, { places, category }: Answers) {
  const read = await Promise.all(
    places.map(async ({ pnu }) => ({
      pnu,
      area_m2: undefined,
      place: await client.fetchQuery(parcelPlaceQuery(pnu)),
      sites:
        category === "land" ? undefined : await client.fetchQuery(parcelBuildingSitesQuery(pnu)),
    })),
  );
  const ids = [
    ...read.map(({ place }) => place.place_id),
    ...landOf(read).others.flatMap(({ place_id }) => place_id ?? []),
  ];
  return {
    place_ids: [...new Set(ids)].slice(0, PLACES_MAX),
    inside: read[0]?.place.enclosing_complex_id ? ("yes" as const) : ("no" as const),
  };
}

/** 토지는 팔고 나서 빌려 쓰지 않아요. */
const howOf = ({ answers, how }: Give): How | null => (answers.category === "land" ? "plain" : how);

/** 올리지 않은 공장의 조건. 고치는 의뢰의 주소는 그대로예요. */
async function siteOf(
  client: QueryClient,
  give: Give,
  address: string,
  before: DealConditions | undefined,
): Promise<DealConditions> {
  const { answers, leave, deposit, rent } = give;
  const { category, sale_price_krw } = answers;
  if (!category) return {};
  const inside = before?.complex?.inside ?? "unknown";
  const ground = before?.site
    ? { place_ids: before.site.place_ids, inside }
    : await groundOf(client, answers);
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

type Asked = { readonly give: Give; readonly set: (to: (was: Give) => Partial<Give>) => void };

function Ask({
  notice,
  mine,
  give: start = BLANK,
  before,
  editing,
}: {
  readonly notice: DealNotice;
  /** 고를 수 있는 내 매물, 또는 이 의뢰의 매물. */
  readonly mine: readonly MyListing[];
  /** 채워 둔 답. 있으면 확인부터 보여요. */
  readonly give?: Give;
  /** 고치거나 다시 맡기는 의뢰. 주소는 그대로예요. */
  readonly before?: DealRequest;
  readonly editing: boolean;
}) {
  const t = useTranslations("deals.agent");
  const deals = useTranslations("deals");
  const router = useRouter();
  const client = useQueryClient();
  const [give, setGive] = useState(start);
  const set: Asked["set"] = (to) => setGive((was) => ({ ...was, ...to(was) }));
  const choosing = mine.length > 0;
  const [at, onAt] = useAt<Step>(start === BLANK ? (choosing ? "which" : "address") : "check");
  const out = useSellOut();
  const back = useWayOut(undefined, ROUTES.me.deal(before?.request_id ?? ""));
  const way = editing && before ? back : out;
  const { places } = give.answers;
  const held = mine.find(({ listing }) => listing.listing_id === give.which);
  const picked = useAddresses(places.map(pnuOf));
  const address = before?.conditions.site?.address ?? picked[0] ?? "";
  const add = useNewDeal();
  const change = useChangeDeal();
  const dealing = useDealing(
    notice,
    async (notice_version) => {
      const how = held ? held.listing.leaseback && "leaseback" : howOf(give);
      const body = {
        purpose: how || "plain",
        conditions: held ? {} : await siteOf(client, give, address, before?.conditions),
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
    ({ request }) => router.push(ROUTES.me.deal(request.request_id) as Route),
  );
  const steps = useSteps({ give, set }, mine, held, address, before);
  const { unverified, refused, submit, busy, ask, agree } = dealing;
  const doing = editing ? "Edit" : "";
  return (
    <Flow
      title={editing ? deals("flow.editing") : t("title")}
      way={way}
      questions={steps}
      at={at}
      onAt={onAt}
      onMap={at.id === "address"}
      reset={String(places.length)}
      check={{
        title: deals(`flow.check${doing}`),
        description: t("check"),
        note: refused ?? <MoneyLine of="sell" fee={notice.fee_percent} />,
        body: (
          <>
            <Money of="sell" fee={notice.fee_percent} />
            <Next kept={held ? "Mine" : "New"} />
            <Named name={deals("who.title")}>
              <Who />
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

const pnuOf = ({ pnu }: { readonly pnu: string }) => pnu;

/** 이 의뢰에서 물을 것들. 올린 매물이면 맡길 곳과 할 말만 물어요. */
function useSteps(
  asked: Asked,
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
        <MultilineTextField
          label={deals("flow.note.label")}
          help={t("note.help")}
          value={note}
          maxLength={NOTE_MAX}
          onChange={(to) => set(() => ({ note: to }))}
        />
      ),
    },
  ];
}

/** 내 매물을 부르는 말: 「가상동 315 공장」, 「매매 38억 5,000만」. */
function useHeldWords() {
  const words = useTranslations("listings.values");
  const priceOf = useListingPrice();
  return {
    nameOf: ({ listing, address }: MyListing) =>
      [address && lotOf(address), words(kindOf(listing))].filter(Boolean).join(" "),
    saleOf: ({ listing }: MyListing) => `${words("DealType.sale")} ${priceOf(listing)}`,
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
  const place = useQuery({ ...parcelPlaceQuery(pnu), enabled: pnu !== "" }).data;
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
