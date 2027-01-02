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
  Stack,
  Text,
  useNarrow,
} from "@perfectory/ui";
import { usePages } from "@perfectory/ui/read";
import type { Route } from "next";
import { useParams, useRouter, useSearchParams, useSelectedLayoutSegments } from "next/navigation";
import { useTranslations } from "next-intl";
import { type ReactNode, useContext, useState } from "react";
import { useAside } from "@/lib/aside";
import { dealsQuery } from "@/lib/data/deals";
import { TalksHeard, talksQuery, useTalkNews } from "@/lib/data/talks";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { useDealCard } from "../deals/deal-cards";
import { MapBoard } from "../frame/map-board";
import { cardsOf, itemsOf } from "../frame/read-panel";
import { useOffice } from "../me/use-business";
import { Photo } from "./about";
import { useAhead, useLastWhen, useOther, useShortName, useVisitWhen } from "./who";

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

/** 누구의 목록인지. 아직 모르면 어느 쪽의 말도 하지 않아요. */
type Whose = "office" | "guest" | undefined;

function ContactPanel({ see, on }: { readonly see: See; readonly on: string | undefined }) {
  const t = useTranslations("talks");
  const router = useRouter();
  const narrow = useNarrow();
  const whose = useAside(
    useOffice().map((office) => (office ? "office" : "guest")),
    "memberships",
  );
  const cards = {
    talk: useTalkCards(on, whose, see === "talk"),
    deal: useDealCards(on, see === "deal"),
  }[see];
  return (
    <Panel
      label={t("title")}
      title={
        whose === "guest" ? (
          <SegmentedControl
            label={t("see")}
            size="m"
            value={see}
            onChange={(to) =>
              router.push((to === "deal" ? ROUTES.me.deals : ROUTES.me.contact) as Route)
            }
            items={SEES.map((value) => ({ value, label: t(`tab.${value}`) }))}
          />
        ) : (
          t("title")
        )
      }
      // 휴대폰에서는 아래 메뉴의 첫 화면이라 나가는 단추가 없어요.
      {...(!narrow && { onClose: () => router.push(ROUTES.listings.index as Route) })}
      cards={cards}
    />
  );
}

/** 대화가 하나도 없을 때. */
function NoTalks({ whose }: { readonly whose: Whose }) {
  const t = useTranslations("talks");
  const router = useRouter();
  if (whose !== "guest") {
    return (
      <Result title={t("none")} {...(whose === "office" && { description: t("noneOffice") })} />
    );
  }
  return (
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
}

function useTalkCards(on: string | undefined, whose: Whose, asked: boolean) {
  const t = useTranslations("talks");
  const [q, setQ] = useState("");
  const { heard } = useContext(TalksHeard);
  const read = usePages(asked ? talksQuery(heard, q) : null);
  const talks = itemsOf(read);
  const cardOf = useTalkCard(on, Date.now());
  const { items, ...cards } = cardsOf(read, {
    some: t("some"),
    count: ({ length: count }) => t("count", { count }),
    cards: (talks) => talks.map(cardOf),
    none: q ? (
      <Result title={t("search.none")} description={t("search.noneWhat")} />
    ) : (
      <NoTalks whose={whose} />
    ),
  });
  const search = {
    id: "search",
    children: <SearchField wide label={t("search.label")} value={q} onSearch={setQ} />,
  };
  const together = {
    id: "together",
    children: (
      <Text typography="caption" color="tertiary">
        {t(talks.some(({ read_only }) => read_only) ? "talk.shut.readOnly" : "together")}
      </Text>
    ),
  };
  return {
    ...cards,
    items: [
      ...(q || talks.length > 0 ? [search] : []),
      ...items,
      ...(whose === "office" && talks.length > 0 ? [together] : []),
    ],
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

function useDealCards(on: string | undefined, asked: boolean) {
  const t = useTranslations("deals");
  const router = useRouter();
  const read = usePages(asked ? dealsQuery : null);
  const cardOf = useDealCard(itemsOf(read), on);
  return cardsOf(read, {
    some: t("some"),
    count: (deals) =>
      t("count", { count: deals.filter(({ status }) => status !== "ended").length }),
    cards: (deals) => deals.map(cardOf),
    none: (
      <Result
        title={t("none")}
        description={t("noneWhat")}
        action={
          <Button onPress={() => router.push(ROUTES.me.help as Route)}>{t("help.title")}</Button>
        }
      />
    ),
  });
}
