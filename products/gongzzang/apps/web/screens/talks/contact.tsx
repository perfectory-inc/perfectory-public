/** @jsxImportSource @perfectory/ui */
"use client";

import type { Conversation } from "@perfectory/platform/member";
import {
  Button,
  Count,
  Panel,
  type PanelCard,
  Result,
  SearchField,
  SegmentedControl,
  Skeleton,
  Stack,
  Text,
  useNarrow,
} from "@perfectory/ui";
import type { Route } from "next";
import { useParams, useRouter, useSearchParams, useSelectedLayoutSegments } from "next/navigation";
import { type ReactNode, useState } from "react";
import { useDeals } from "@/lib/data/deals";
import { TalksHeard, useTalkNews, useTalks } from "@/lib/data/talks";
import dealsWords from "@/lib/i18n/messages/deals.ko.json";
import talksWords from "@/lib/i18n/messages/talks.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { Seen } from "@/parts/card";
import { useDealCard } from "../deals/deal-cards";
import { Failed } from "../find/listing-list";
import { MapBoard } from "../frame/map-board";
import { useOffice } from "../me/use-business";
import { Photo } from "./about";
import { useAhead, useLastWhen, useOther, useShortName, useVisitWhen } from "./who";

const useTranslations = translationsFrom(dealsWords, talksWords);

const SEES = ["talk", "deal"] as const;
type See = (typeof SEES)[number];

/** `/me/contact`: 채팅과 내 의뢰의 목록, 그 옆에 열리는 대화 하나나 의뢰 하나. */
export function Contact({ children }: { readonly children: ReactNode }): React.ReactElement {
  const { id } = useParams<{ id?: string }>();
  const at = useSelectedLayoutSegments();
  const asked = useSearchParams().get("see");
  const second = at.length > 0;
  const see = at[0] === "deal" || (!second && asked === "deal") ? "deal" : "talk";
  return (
    <TalksHeard value={useTalkNews()}>
      <MapBoard>
        <Slot covered={second}>
          <ContactPanel see={see} on={id} />
        </Slot>
        {second && <Slot second>{children}</Slot>}
      </MapBoard>
    </TalksHeard>
  );
}

type Pages = {
  readonly isPending: boolean;
  readonly isLoadingError: boolean;
  readonly isFetchNextPageError: boolean;
  readonly hasNextPage: boolean;
  readonly fetchNextPage: () => unknown;
  readonly refetch: () => unknown;
  readonly error: unknown;
};

/** 한 쪽씩 이어 읽는 목록의 카드들: 못 읽었으면 다시 읽기, 비었으면 `none`, 남았으면 끝에서 더 읽어요. */
export function pagedCards(read: Pages, cards: readonly PanelCard[], none: ReactNode): PanelCard[] {
  if (read.isLoadingError) {
    return [
      { id: "failed", children: <Failed of={read.error} again={() => void read.refetch()} /> },
    ];
  }
  if (cards.length === 0) return [{ id: "none", children: none }];
  if (!read.hasNextPage) return [...cards];
  const next = () => void read.fetchNextPage();
  const more = read.isFetchNextPageError ? (
    <Failed again={next} />
  ) : (
    <Seen key={cards.length} onSeen={next}>
      <Skeleton size="block" />
    </Seen>
  );
  return [...cards, { id: "more", children: more }];
}

function ContactPanel({ see, on }: { readonly see: See; readonly on: string | undefined }) {
  const t = useTranslations("talks");
  const router = useRouter();
  const narrow = useNarrow();
  const office = useOffice();
  const cards = {
    talk: useTalkCards(on, Boolean(office), see === "talk"),
    deal: useDealCards(on, see === "deal"),
  }[see];
  return (
    <Panel
      label={t("title")}
      title={
        office ? (
          t("title")
        ) : (
          <SegmentedControl
            label={t("see")}
            size="m"
            value={see}
            onChange={(to) =>
              router.push((to === "deal" ? ROUTES.me.deals : ROUTES.me.contact) as Route)
            }
            items={SEES.map((value) => ({ value, label: t(`tab.${value}`) }))}
          />
        )
      }
      // 휴대폰에서는 아래 메뉴의 첫 화면이라 나가는 단추가 없어요.
      {...(!narrow && { onClose: () => router.push(ROUTES.listings.index as Route) })}
      cards={cards}
    />
  );
}

function useTalkCards(on: string | undefined, office: boolean, enabled: boolean) {
  const t = useTranslations("talks");
  const router = useRouter();
  const [q, setQ] = useState("");
  const read = useTalks(enabled, q);
  const cardOf = useTalkCard(on, read.dataUpdatedAt);
  const talks = read.data?.pages.flatMap(({ items }) => items) ?? [];
  const none = office ? (
    <Result title={t("none")} description={t("noneOffice")} />
  ) : (
    <Result
      title={t("none")}
      description={t("noneWhat")}
      action={
        <Button variant="weak" onPress={() => router.push(ROUTES.listings.index as Route)}>
          {t("find")}
        </Button>
      }
    />
  );
  const items = pagedCards(
    read,
    talks.map(cardOf),
    q ? <Result title={t("search.none")} description={t("search.noneWhat")} /> : none,
  );
  if (q || talks.length > 0) {
    items.unshift({
      id: "search",
      children: <SearchField wide label={t("search.label")} value={q} onSearch={setQ} />,
    });
  }
  if (office && talks.length > 0) {
    items.push({
      id: "together",
      children: (
        <Text typography="caption" color="tertiary">
          {t(talks.some(({ read_only }) => read_only) ? "talk.shut.readOnly" : "together")}
        </Text>
      ),
    });
  }
  return {
    title: read.data && !read.hasNextPage ? t("count", { count: talks.length }) : t("some"),
    loading: read.isPending,
    items,
  };
}

/** 대화 하나: 상대와 안 읽은 수(없으면 때), 무엇에 대한 것인지, 마지막 글. */
function useTalkCard(on: string | undefined, now: number): (talk: Conversation) => PanelCard {
  const t = useTranslations("talks");
  const router = useRouter();
  const otherOf = useOther();
  const whenOf = useLastWhen();
  const shortName = useShortName();
  const lastSaid = (last: Conversation["last_message"]) => {
    if (last?.unsent) return t("unsent");
    if (last?.visit) return t(`visit.last.${last.visit.step}`);
    if (last?.text) return last.text;
    if (last?.listing) return t("offer.sent");
    return last?.photos ? t("photos", { count: last.photos }) : t("noText");
  };
  return (talk) => {
    const { conversation_id: id, listing, last_message: last, state } = talk;
    // 답할 수 없는 사람에게는 답을 기다리는 수를 보채지 않아요.
    const unread = talk.read_only ? 0 : talk.unread;
    const { name, role } = otherOf(talk);
    const shut = state === "closed" || (state === "blocked" && talk.mine_to_open);
    const text = shut ? t(state) : lastSaid(last);
    return {
      id,
      label: `${name}, ${text}`,
      current: id === on,
      onPress: () => router.push(ROUTES.me.talk(id) as Route),
      children: (
        <Stack row gap="12" align="start">
          <Stack gap="4" grow>
            <Stack row between align="center" gap="8">
              <Text typography="body-small" strong>
                {name}
              </Text>
              {unread > 0 ? (
                <Count value={unread} label={t("unread")} />
              ) : (
                <Text typography="caption" color="tertiary">
                  {last && whenOf(last.sent_at, now)}
                </Text>
              )}
            </Stack>
            <Text typography="caption" color="tertiary">
              {[role, listing ? shortName(listing) : t("ofDeal")].filter(Boolean).join(" · ")}
            </Text>
            <Visiting visit={talk.visit} now={now} />
            <Text typography="body-small" color={unread > 0 ? "primary" : "secondary"} oneLine>
              {text}
            </Text>
          </Stack>
          {listing && <Photo of={listing} />}
        </Stack>
      ),
    };
  };
}

/** 정해진 약속 한 줄. 만날 때가 지나면 사라져요. */
function Visiting({ visit, now }: { readonly visit: Conversation["visit"]; readonly now: number }) {
  const t = useTranslations("talks.visit");
  const whenOf = useVisitWhen();
  const ahead = useAhead(visit);
  return (
    ahead && (
      <Text typography="caption" color="brand">
        {t("coming", { when: whenOf(ahead.starts_at, now) })}
      </Text>
    )
  );
}

function useDealCards(on: string | undefined, enabled: boolean) {
  const t = useTranslations("deals");
  const router = useRouter();
  const read = useDeals(enabled);
  const deals = read.data?.pages.flatMap(({ items }) => items) ?? [];
  const cardOf = useDealCard(deals, on);
  const open = deals.filter(({ status }) => status !== "ended").length;
  const none = (
    <Result
      title={t("none")}
      description={t("noneWhat")}
      action={
        <Button onPress={() => router.push(ROUTES.me.help as Route)}>{t("help.title")}</Button>
      }
    />
  );
  return {
    title: read.data && !read.hasNextPage ? t("count", { count: open }) : t("some"),
    loading: read.isPending,
    items: pagedCards(read, deals.map(cardOf), none),
  };
}
