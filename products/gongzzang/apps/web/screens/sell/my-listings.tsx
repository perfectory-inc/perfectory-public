/** @jsxImportSource @perfectory/ui */
"use client";

import type { Membership } from "@perfectory/platform/member";
import {
  Alert,
  Button,
  Panel,
  type PanelCard,
  Result,
  SegmentedControl,
  Stack,
  Text,
} from "@perfectory/ui";
import { isWaiting, usePages } from "@perfectory/ui/read";
import type { Route } from "next";
import { useParams, useRouter, useSearchParams, useSelectedLayoutSegment } from "next/navigation";
import { useTranslations } from "next-intl";
import { type ReactNode, useCallback, useState } from "react";
import { useAsides } from "@/lib/aside";
import { type MyListing, type MyListingsScope, myListingsQuery } from "@/lib/listings/mutations";
import { useOfferedBadges } from "@/lib/listings/offered";
import { kindOf } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { shortTownOf } from "@/lib/listings/said";
import { dotsOf } from "@/lib/map/dots-of";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { Split } from "@/parts/card";
import { OwnThumb } from "@/parts/photos";
import { MapBoard } from "../frame/map-board";
import { cardsOf, itemsOf, ReadPanel } from "../frame/read-panel";
import { useOnMap } from "../frame/use-on-map";
import { useMemberships } from "../me/use-business";
import { useSellOut } from "../me/way-out";
import { AskingBoard } from "./asking-board";
import { usePeople, whereMay } from "./in-charge";
import { lacksAdvertised, useMissing } from "./missing";
import { isAsked, nextOf, STANDING_COLORS, STANDINGS, type Standing, standingOf } from "./standing";
import { photosOf } from "./use-act";

/**
 * 내 매물과, 그 옆에 열리는 매물 하나(`/me/listings/<번호>`)나 여럿의 담당자 바꾸기. 서류를 내는 넓은 판은 혼자
 * 서요.
 */
export function MyListings({ children }: { readonly children: ReactNode }): React.ReactElement {
  const { id } = useParams<{ id?: string }>();
  const second = useSelectedLayoutSegment() !== null;
  const asked = useSearchParams();
  if (id && asked.has("papers")) {
    return <AskingBoard onMap={false}>{children}</AskingBoard>;
  }
  const board = (
    <MapBoard>
      <Slot covered={second}>
        <ListPanel on={id} />
      </Slot>
      {second && <Slot second>{children}</Slot>}
    </MapBoard>
  );
  return asked.get("edit") === "address" ? (
    <AskingBoard onMap wide={board}>
      {children}
    </AskingBoard>
  ) : (
    board
  );
}

const ALL = "all";

/** 내 것부터 보여요. 매물을 맡지 못하는 사람이 적은 매물은 사무소의 다른 분이 맡아서, 그 사람에게는 사무소의 것부터예요. */
const firstScope = (memberships: readonly Membership[]): MyListingsScope =>
  memberships.length > 0 && memberships.every(({ can }) => !can.includes("take_charge"))
    ? "office"
    : "own";

const no = () => false;

function ListPanel({ on }: { readonly on: string | undefined }) {
  const t = useTranslations("sell.mine");
  return (
    <ReadPanel title={t("title")} way={useSellOut()} read={useMemberships()}>
      {(memberships) => <Mine memberships={memberships} on={on} />}
    </ReadPanel>
  );
}

function Mine({
  memberships,
  on,
}: {
  readonly memberships: readonly Membership[];
  readonly on: string | undefined;
}) {
  const t = useTranslations("sell.mine");
  const router = useRouter();
  const wayOut = useSellOut();
  const [scope = firstScope(memberships), setScope] = useState<MyListingsScope>();
  const [standing, setStanding] = useState<Standing | typeof ALL>(ALL);
  const read = usePages(myListingsQuery(scope));
  const listings = itemsOf(read);
  // 소속의 매물은 누가 맡았는지도 말해요.
  const people = useAsides(usePeople(scope === "office" ? memberships : []), "people").flatMap(
    (some = []) => some,
  );
  const cardOf = useMyCard(
    on,
    ({ state }) => people.find(({ member_id }) => member_id === state.owner_member_id)?.called,
  );
  const rows = listings.map((held) => ({ held, at: standingOf(held.state) }));
  const counted = STANDINGS.map((each) => ({
    each,
    count: rows.filter(({ at }) => at === each).length,
  })).filter(({ count }) => count > 0);
  // 고른 상태의 매물이 하나도 남지 않으면 모두 보여요.
  const shown = counted.some(({ each }) => each === standing) ? standing : ALL;
  const onListing = useCallback(
    (id: string) => router.push(ROUTES.me.listing(id) as Route),
    [router],
  );
  useOnMap({ listings: dotsOf(listings), complexes: [], settled: !isWaiting(read), on }, onListing);
  const paused = usePaused(listings);
  const asked = useAsked(listings, memberships);
  // 다음 쪽이 남아 있으면 모두 몇 개인지 아직 몰라요.
  const whole = read.match({
    waiting: no,
    lost: no,
    read: (listed) => listed.match({ whole: () => true, more: no, lost: no }),
  });
  const num = (count: number) => (whole ? ` ${count}` : "");
  const { title, ...cards } = cardsOf(read, {
    some: t("title"),
    count: ({ length: count }) => t("count", { count }),
    cards: () => [
      ...paused,
      ...asked,
      ...rows.filter(({ at }) => shown === ALL || at === shown).map(({ held }) => cardOf(held)),
    ],
    none: (
      <Result
        title={t(`none.${scope}`)}
        description={t("none.what")}
        action={
          <Button onPress={() => router.push(ROUTES.listings.new as Route)}>{t("new")}</Button>
        }
      />
    ),
  });
  return (
    <Panel
      label={t("title")}
      title={<Whose of={memberships} scope={scope} onScope={setScope} />}
      {...wayOut}
      actions={
        rows.length > 0 && (
          <HeadAct handing={scope === "office" && whereMay(memberships, "oversee").length > 0} />
        )
      }
      cards={{
        ...cards,
        ...(rows.length > 0
          ? {
              tabs: {
                label: t("standing"),
                value: shown,
                onChange: setStanding,
                items: [
                  { value: ALL, label: `${t("all")}${num(rows.length)}` },
                  ...counted.map(({ each, count }) => ({
                    value: each,
                    label: `${t(`tab.${each}`)}${num(count)}`,
                  })),
                ],
              },
            }
          : { title }),
      }}
    />
  );
}

/** 목록 머리의 할 일: 매물 올리기, 대표가 소속의 매물을 볼 때는 담당자 바꾸기. */
function HeadAct({ handing }: { readonly handing: boolean }) {
  const t = useTranslations("sell.mine");
  const router = useRouter();
  const to = handing ? ROUTES.me.listingsHandOver : ROUTES.listings.new;
  return (
    <Button
      size="s"
      color={handing ? "neutral" : "brand"}
      variant="weak"
      onPress={() => router.push(to as Route)}
    >
      {t(handing ? "handOver" : "new")}
    </Button>
  );
}

/** 소속이 쉬어 잠시 내려간 매물이 있으면 맨 위의 한 장. */
function usePaused(held: readonly MyListing[]): readonly PanelCard[] {
  const t = useTranslations("sell.mine");
  const count = held.filter(({ state }) => state.hidden === "organization_paused").length;
  if (count === 0) return [];
  return [
    {
      id: "paused",
      children: (
        <Alert color="yellow" icon="lock" title={t("paused", { count })}>
          {t("pausedWhat")}
        </Alert>
      ),
    },
  ];
}

/** 사무소의 매물 여럿이 답을 기다리면 한 번에 답하러 가는 한 장. 하나면 그 매물에서 답해요. */
function useAsked(
  held: readonly MyListing[],
  memberships: readonly Membership[],
): readonly PanelCard[] {
  const t = useTranslations("sell.answerAll");
  const router = useRouter();
  const office = memberships.find(({ organization }) => organization.kind === "brokerage");
  const id = office?.organization.organization_id;
  const waits = held.filter((each) => isAsked(each) && each.state.organization_id === id);
  if (!office || waits.length < 2) return [];
  return [
    {
      id: "asked",
      children: (
        <Stack gap="12" align="start">
          <Alert color="yellow" icon="bell" title={t("ask")}>
            {t("askWhat")}
          </Alert>
          <Button onPress={() => router.push(ROUTES.me.listingsAnswer as Route)}>
            {t("title")}
          </Button>
        </Stack>
      ),
    },
  ];
}

/** 소속이 있으면 내 것과 소속의 것을 갈라 봐요. */
function Whose({
  of: [first],
  scope,
  onScope,
}: {
  readonly of: readonly Membership[];
  readonly scope: MyListingsScope;
  readonly onScope: (scope: MyListingsScope) => void;
}) {
  const t = useTranslations("sell.mine");
  if (!first) return t("title");
  return (
    <SegmentedControl
      label={t("whose")}
      size="m"
      value={scope}
      onChange={onScope}
      items={[
        { value: "own", label: t("title") },
        { value: "office", label: t(`office.${first.organization.kind}`) },
      ]}
    />
  );
}

/** 카드에서 바로 할 일의 말과 가는 곳. */
function todoOf(held: MyListing, at: Standing, lacks: boolean) {
  const id = held.listing.listing_id;
  // 묻기 전에도 채울 수 있게, 보이는 동안에 말해요.
  if (lacks) return { todo: "advertised", to: ROUTES.me.listingEdit(id, "advertised") } as const;
  if (at !== "fix" && at !== "draft") return null;
  const papers = at === "draft" && nextOf(held) === "submit";
  return { todo: at, to: papers ? ROUTES.me.listingPapers(id) : ROUTES.me.listing(id) } as const;
}

/** 내 매물 하나: 지금 어디에 있는지 → 값 → 무엇·어디 → 맡은 사람. 할 일이 있으면 그 단추까지. */
function useMyCard(
  on: string | undefined,
  nameOf: (held: MyListing) => string | undefined,
): (held: MyListing) => PanelCard {
  const t = useTranslations("sell");
  const words = useTranslations("listings.values");
  const priceOf = useDealPrice();
  const missing = useMissing();
  const router = useRouter();
  return (held) => {
    const { listing, state, address } = held;
    const { listing_id: id } = listing;
    const at = standingOf(state);
    const kind = words(kindOf(listing));
    const price = priceOf(listing);
    const said = state.contract && at === "shown" ? t("mine.entrusted") : t(`standing.${at}`);
    const go = (to: string) => () => router.push(to as Route);
    const [photo] = photosOf(held);
    const name = nameOf(held);
    const lacks = state.can_edit && (at === "shown" || at === "paused") && lacksAdvertised(held);
    const next = todoOf(held, at, lacks);
    return {
      id,
      label: `${kind} ${price}, ${said}`,
      current: id === on,
      onPress: go(ROUTES.me.listing(id)),
      ...(next && {
        foot: (
          <Button block variant={at === "fix" ? "fill" : "weak"} onPress={go(next.to)}>
            {t(`todo.${next.todo}`)}
          </Button>
        ),
      }),
      children: (
        <Stack row gap="12" align="start">
          <Stack gap="4" grow>
            <Text typography="caption" color={STANDING_COLORS[at]} strong>
              {said}
            </Text>
            <Text typography="body" strong>
              {price}
            </Text>
            <Where of={held} kind={kind} address={address && shortTownOf(address)} />
            {lacks && (
              <Text typography="caption" color="danger">
                {t("mine.missing", { names: missing(state.missing) })}
              </Text>
            )}
            {name && (
              <Text typography="caption" color="tertiary">
                {t("mine.by", { name })}
              </Text>
            )}
          </Stack>
          {photo && <OwnThumb src={photo.src} />}
        </Stack>
      ),
    };
  };
}

/** 무엇·어디. 한 건물의 호가 여럿이면 어느 호인지로 갈라 봐요. */
function Where({
  of: { listing },
  kind,
  address,
}: {
  readonly of: MyListing;
  readonly kind: string;
  readonly address: string | null;
}) {
  const t = useTranslations("find.card");
  const offered = useOfferedBadges(listing, true);
  return (
    <Text typography="caption" color="tertiary">
      <Split items={[kind, address ?? t("addressWait"), ...offered]} />
    </Text>
  );
}
