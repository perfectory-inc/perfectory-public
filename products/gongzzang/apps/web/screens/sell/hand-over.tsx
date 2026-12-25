/** @jsxImportSource @perfectory/ui */
"use client";

import {
  handOverListingsMutation,
  listingsInChargeOptions,
} from "@perfectory/platform/listing/query";
import type { Organization } from "@perfectory/platform/member";
import { organizationMembersOptions } from "@perfectory/platform/member/query";
import {
  Alert,
  Button,
  Checkbox,
  Form,
  Panel,
  PanelSection,
  RadioCards,
  Result,
  Skeleton,
  Stack,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";
import { refusalDetail } from "@/lib/api/refusal";
import { organizationName } from "@/lib/data/business";
import { MY_LISTINGS_KEY, type MyListing, newestListingKey } from "@/lib/listings/mutations";
import { kindOf } from "@/lib/listings/platform";
import { useListingPrice } from "@/lib/listings/price";
import { ROUTES } from "@/lib/routes";
import { Split } from "@/parts/card";
import { OwnThumb } from "@/parts/photos";
import { lotOf } from "../find/listing-card";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { useBusiness } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { type InCharge, usePeople, useRepresented } from "./in-charge";
import { photosOf } from "./use-act";
import { useMyListings } from "./use-my-listings";

/**
 * 담당자 바꾸기. 대표가 매물 하나(`held`)나 여럿을 같은 사무소나 사업자의 다른 사람에게 맡겨요. 새 소식은 그때부터 그
 * 사람에게 가요.
 */
export function HandOver({ held }: { readonly held?: MyListing }): React.ReactElement {
  const t = useTranslations("sell.handOver");
  const way = useWay(held);
  const business = useBusiness();
  const mine = useRepresented();
  const [picked, setPicked] = useState<string>();
  const at = (of?: string | null) => mine.find(({ organization_id }) => organization_id === of);
  const now = held ? at(held.state.organization_id) : (at(picked) ?? mine[0]);
  const people = useQuery({
    ...organizationMembersOptions({ path: { organization_id: now?.organization_id ?? "" } }),
    enabled: now !== undefined,
  });
  if (!now) {
    const none = { title: t("notMine"), what: t("notMineWhat") };
    return <WaitingPanel title={t("title")} way={way} read={business} none={none} />;
  }
  if (!people.data) return <WaitingPanel title={t("title")} way={way} read={waitOn(people)} />;
  return (
    <Handing
      key={now.organization_id}
      of={now}
      {...(held && { held })}
      {...(!held && mine.length > 1 && { among: mine, onAmong: setPicked })}
    />
  );
}

/** 하나를 바꾸러 왔으면 그 매물로 돌아가요. */
const useWay = (held?: MyListing) =>
  useWayOut(held && ROUTES.me.listing(held.listing.listing_id), ROUTES.me.listings);

/** 끝난 매물에는 맡을 일이 없어요. */
const isOpen = ({ state }: MyListing) =>
  !(state.publication === "closed" && state.revision === "none");

const isOf = (member: string) => (each: MyListing) => each.state.owner_member_id === member;

/** `of` 의 끝나지 않은 매물 모두. 누가 무엇을 맡았는지 다 보고 고르게 끝까지 읽어요. */
function useOpenListings(of: string, enabled: boolean) {
  const read = useMyListings("office", enabled);
  const { hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = read;
  const more = enabled && hasNextPage && !isFetching && !isFetchNextPageError;
  useEffect(() => {
    if (more) void fetchNextPage();
  }, [more, fetchNextPage]);
  return {
    listings: (read.data?.pages ?? [])
      .flatMap(({ items }) => items)
      .filter((held) => held.state.organization_id === of && isOpen(held)),
    reading: read.isPending || hasNextPage,
    failed: read.isLoadingError || isFetchNextPageError,
    again: () => void (isFetchNextPageError ? fetchNextPage() : read.refetch()),
  };
}

function Handing({
  of,
  held,
  among,
  onAmong,
}: {
  readonly of: Organization;
  readonly held?: MyListing;
  /** 내가 대표인 곳이 여럿이면 어디의 매물인지부터 골라요. */
  readonly among?: readonly Organization[];
  readonly onAmong?: (id: string) => void;
}) {
  const t = useTranslations("sell.handOver");
  const router = useRouter();
  const queryClient = useQueryClient();
  const way = useWay(held);
  const { organization_id, kind } = of;
  const path = { organization_id };
  const people = [...usePeople([of]).values()].filter(({ role }) => role !== "assistant");
  const noteOf = useNote(organization_id);
  const open = useOpenListings(organization_id, !held);
  const [ids, setIds] = useState<ReadonlySet<string>>(new Set());
  const [to, setTo] = useState<string>();
  const [pressed, setPressed] = useState(false);

  const picked = held ? [held] : open.listings.filter(({ listing }) => ids.has(listing.listing_id));
  // 고른 매물을 이미 모두 맡은 사람에게는 넘길 것이 없어요.
  const takers = people.filter(
    ({ member_id }) => picked.length === 0 || !picked.every(isOf(member_id)),
  );
  const taker = takers.find(({ member_id }) => member_id === to);
  const moving = taker ? picked.filter((each) => !isOf(taker.member_id)(each)) : picked;

  const give = useMutation({
    ...handOverListingsMutation(),
    onSuccess: ({ count }) => {
      const name = taker?.called ?? "";
      toast(held ? t("doneOne", { name }) : t("done", { count, name }));
      router.push(
        (held ? ROUTES.me.listing(held.listing.listing_id) : ROUTES.me.listings) as Route,
      );
    },
    onSettled: () =>
      Promise.all([
        queryClient.invalidateQueries({ queryKey: MY_LISTINGS_KEY }),
        queryClient.invalidateQueries({ queryKey: listingsInChargeOptions({ path }).queryKey }),
        ...moving.map(({ listing }) =>
          queryClient.invalidateQueries({ queryKey: newestListingKey(listing.listing_id) }),
        ),
      ]),
  });

  if (people.length < 2) return <Alone of={of} way={way} />;
  return (
    <Form
      onSubmit={() => {
        setPressed(true);
        if (!taker || moving.length === 0) return;
        const listing_ids = moving.map(({ listing }) => listing.listing_id);
        give.mutate({ path, body: { to: taker.member_id, listing_ids } });
      }}
    >
      <Panel
        title={t("title")}
        {...way}
        note={
          give.isError && (
            <div role="alert">
              <Alert color="red" icon="warning">
                {refusalDetail(give.error, t("failed"))}
              </Alert>
            </div>
          )
        }
        footer={
          <Button block size="l" type="submit" loading={give.isPending || give.isSuccess}>
            {held || moving.length === 0 ? t("title") : t("give", { count: moving.length })}
          </Button>
        }
      >
        {among && onAmong && (
          <PanelSection look="question" title={t("among")}>
            <RadioCards
              label={t("among")}
              value={organization_id}
              onChange={onAmong}
              items={among.map((each) => ({
                value: each.organization_id,
                label: organizationName(each),
              }))}
            />
          </PanelSection>
        )}
        {held ? (
          <PanelSection>
            <One held={held} by={people.find(({ member_id }) => isOf(member_id)(held))?.called} />
          </PanelSection>
        ) : (
          <Which
            people={people}
            read={open}
            ids={ids}
            onIds={setIds}
            lacking={pressed && picked.length === 0}
          />
        )}
        <PanelSection look="question" title={t("who")} description={t("whoWhat")}>
          <RadioCards
            label={t("who")}
            value={taker?.member_id}
            onChange={setTo}
            items={takers.map((person) => ({
              value: person.member_id,
              label: person.me ? t("me", { name: person.called }) : person.called,
              note: noteOf(person),
            }))}
            // 빠진 것은 묻는 차례로 말해요. 매물부터예요.
            {...(!taker && picked.length > 0 && { check: t("whoLack") })}
          />
          {kind === "brokerage" && (
            <Text as="p" typography="caption" color="tertiary">
              {t("noAssistant")}
            </Text>
          )}
        </PanelSection>
      </Panel>
    </Form>
  );
}

/** 받을 사람 아래의 말: 직위와 지금 맡은 매물 수. 수를 못 읽어도 고를 수는 있어요. */
function useNote(organization_id: string) {
  const t = useTranslations("sell.handOver");
  const { data } = useQuery(listingsInChargeOptions({ path: { organization_id } }));
  return ({ member_id, does }: InCharge) => {
    const count = data?.find((each) => each.member_id === member_id)?.count ?? 0;
    return [does, data && t("holds", { count })].filter(Boolean).join(" · ");
  };
}

/** 받을 사람이 아직 없을 때. */
function Alone({
  of: { kind, organization_id },
  way,
}: {
  readonly of: Organization;
  readonly way: ReturnType<typeof useWay>;
}) {
  const t = useTranslations("sell.handOver");
  const router = useRouter();
  return (
    <Panel title={t("title")} {...way}>
      <PanelSection>
        <Result
          title={t("alone")}
          description={t(`aloneWhat.${kind}`)}
          action={
            kind === "brokerage" && (
              <Button
                onPress={() => router.push(ROUTES.me.organizationInvite(organization_id) as Route)}
              >
                {t("invite")}
              </Button>
            )
          }
        />
      </PanelSection>
    </Panel>
  );
}

/** 넘길 매물을 지금 맡은 사람마다 묶어 골라요. */
function Which({
  people,
  read: { listings, reading, failed, again },
  ids,
  onIds,
  lacking,
}: {
  readonly people: readonly InCharge[];
  readonly read: ReturnType<typeof useOpenListings>;
  readonly ids: ReadonlySet<string>;
  readonly onIds: (ids: ReadonlySet<string>) => void;
  /** 고르지 않고 눌렀어요. */
  readonly lacking: boolean;
}) {
  const t = useTranslations("sell.handOver");
  return (
    <PanelSection look="question" title={t("which")}>
      {lacking && (
        <Text as="p" typography="body-small" color="danger" role="alert">
          {t("whichLack")}
        </Text>
      )}
      {people.map((person) => (
        <Theirs
          key={person.member_id}
          person={person}
          listings={listings.filter(isOf(person.member_id))}
          ids={ids}
          onIds={onIds}
        />
      ))}
      {failed ? (
        <Result
          failed
          title={t("listingsFailed")}
          action={
            <Button color="neutral" variant="weak" onPress={again}>
              {t("again")}
            </Button>
          }
        />
      ) : (
        reading && <Skeleton size="block" />
      )}
      {!reading && listings.length === 0 && (
        <Text as="p" typography="body-small" color="tertiary">
          {t("noListings")}
        </Text>
      )}
    </PanelSection>
  );
}

/** 매물 하나를 한 줄로: 무엇·어디와 값. */
function useLine() {
  const words = useTranslations("listings.values");
  const wait = useTranslations("find.card");
  const priceOf = useListingPrice();
  return ({ listing, address }: MyListing) => ({
    what: words(kindOf(listing)),
    where: address ? lotOf(address) : wait("addressWait"),
    price: `${words(`DealType.${listing.deal_type}`)} ${priceOf(listing)}`,
  });
}

/** 넘기려는 매물 하나와, 지금 맡은 사람. */
function One({ held, by }: { readonly held: MyListing; readonly by: string | undefined }) {
  const t = useTranslations("sell.handOver");
  const { what, where, price } = useLine()(held);
  const [photo] = photosOf(held);
  return (
    <Stack row gap="12" align="start">
      <Stack gap="4" grow>
        {by && (
          <Text typography="caption" color="tertiary">
            {t("now", { name: by })}
          </Text>
        )}
        <Text as="h3" typography="title-small">
          {price}
        </Text>
        <Text typography="caption" color="tertiary">
          <Split items={[what, where]} />
        </Text>
      </Stack>
      {photo && <OwnThumb src={photo.src} />}
    </Stack>
  );
}

/** 한 사람이 맡은 매물들을 골라요. */
function Theirs({
  person,
  listings,
  ids,
  onIds,
}: {
  readonly person: InCharge;
  readonly listings: readonly MyListing[];
  readonly ids: ReadonlySet<string>;
  readonly onIds: (ids: ReadonlySet<string>) => void;
}) {
  const t = useTranslations("sell.handOver");
  const lineOf = useLine();
  if (listings.length === 0) return null;
  const every = listings.every(({ listing }) => ids.has(listing.listing_id));
  const turn = (on: boolean, each: readonly MyListing[]) => {
    const next = new Set(ids);
    for (const { listing } of each) {
      if (on) next.add(listing.listing_id);
      else next.delete(listing.listing_id);
    }
    onIds(next);
  };
  return (
    <Stack gap="12">
      <Stack row between align="center">
        <Text typography="body-small" strong>
          {t("theirs", { name: person.called, count: listings.length })}
        </Text>
        <TextButton size="body-small" onPress={() => turn(!every, listings)}>
          {t(every ? "none" : "every")}
        </TextButton>
      </Stack>
      {listings.map((held) => {
        const { what, where, price } = lineOf(held);
        return (
          <Checkbox
            key={held.listing.listing_id}
            label={`${what} ${where} · ${price}`}
            checked={ids.has(held.listing.listing_id)}
            onChange={(on) => turn(on, [held])}
          />
        );
      })}
    </Stack>
  );
}
