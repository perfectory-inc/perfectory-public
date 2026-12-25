/** @jsxImportSource @perfectory/ui */
"use client";

import { formatClock } from "@perfectory/korean";
import type {
  Conversation,
  ConversationAuthor,
  ConversationMessage,
} from "@perfectory/platform/member";
import {
  Alert,
  Button,
  type ChatBubble,
  ChatBubbles,
  type ChatPhoto,
  IconButton,
  Menu,
  type MenuProps,
  Panel,
  Stack,
  Text,
  toast,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { refusalOf } from "@/lib/api/refusal";
import { photoOf } from "@/lib/data/talk-photos";
import { type Line, type Turn, talkQuery, useSaid, useTurn } from "@/lib/data/talks";
import { ROUTES } from "@/lib/routes";
import { useMembership } from "../frame/member";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { useWayOut } from "../me/way-out";
import { dayOf, useDay } from "../notifications/when";
import { About } from "./about";
import { useActs } from "./acts";
import { useVisits } from "./visit";
import { useOther } from "./who";
import { Write } from "./write";

/** `/me/contact/<번호>`: 대화 하나. 글을 읽고 쓰고, 닫거나 차단해요. */
export function Talk({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("talks.talk");
  const way = useWayOut(undefined, ROUTES.me.contact);
  const read = useQuery(talkQuery(id));
  if (!read.data) {
    return (
      <WaitingPanel
        title={t("title")}
        way={way}
        read={waitOn(read)}
        none={{ title: t("gone"), what: t("goneWhat") }}
      />
    );
  }
  return <Open key={id} talk={read.data} way={way} />;
}

function Open({
  talk,
  way,
}: {
  readonly talk: Conversation;
  readonly way: ReturnType<typeof useWayOut>;
}) {
  const t = useTranslations("talks.talk");
  const { name } = useOther()(talk);
  const { read, lines, earlier, say, again } = useSaid(talk.conversation_id);
  const now = read.data ?? talk;
  const { state, mine_to_open: mine } = now;
  const suspended = useMembership()?.state === "suspended";
  const { watching, why } = shutOf(now, suspended);
  const turning = useTurning(talk, state, mine);
  const acts = useActs(talk, watching ? undefined : turning.block);
  const visits = useVisits(talk, lines, read.data?.visits, !watching && state === "open");
  const { bubbles, unsaid } = useBubbles(
    talk,
    lines,
    read.data,
    suspended ? none : acts.actsOf,
    visits,
  );
  if (!read.data) return <WaitingPanel title={name} way={way} read={waitOn(read)} />;
  return (
    <Panel
      label={t("of", { who: name })}
      title={name}
      {...way}
      actions={!watching && turning.menu}
      ask={acts.ask ?? visits.ask ?? turning.ask}
      note={(why || unsaid) && <Notes why={why} unsaid={unsaid} />}
      footer={
        !watching && (state === "open" ? <Write onSay={say} more={visits.more} /> : turning.back)
      }
    >
      <ChatBubbles
        who={name}
        items={bubbles}
        onResend={again}
        about={
          <Stack gap="8">
            <About of={talk} />
            {visits.coming}
            {talk.for_a_buyer && (
              <Text as="p" typography="caption" color="secondary">
                {t("forBuyer")}
              </Text>
            )}
          </Stack>
        }
        none={t(talk.listing ? "helloHint" : "ask")}
        {...(read.data.more && {
          earlier: { onLoad: earlier.load, failed: earlier.failed },
        })}
      />
    </Panel>
  );
}

/** 쓰는 칸 위의 말: 담당하는 분이 바뀌었거나, 지금은 쓸 수 없어요. */
function Notes({
  why,
  unsaid,
}: {
  readonly why: ReturnType<typeof shutOf>["why"];
  readonly unsaid: boolean;
}) {
  const t = useTranslations("talks.talk");
  return (
    <Stack gap="8">
      {unsaid && <Alert icon="person">{t("changedNote")}</Alert>}
      {why && <Alert icon="lock">{t(`shut.${why}`)}</Alert>}
    </Stack>
  );
}

/** 쓸 수 없는 까닭(`why`)과, 읽기만 하는 사람인지(`watching`). 상대가 차단한 것은 말하지 않아요. */
function shutOf(
  {
    state,
    mine_to_open: mine,
    read_only,
  }: Pick<Conversation, "state" | "mine_to_open" | "read_only">,
  suspended: boolean,
) {
  if (suspended) return { watching: true, why: "held" } as const;
  if (read_only) return { watching: true, why: "readOnly" } as const;
  if (state === "open") return { watching: false, why: undefined } as const;
  if (state === "closed") {
    return { watching: false, why: mine ? "closed" : "closedByOther" } as const;
  }
  return { watching: false, why: state === "blocked" && mine ? "blocked" : "paused" } as const;
}

/** 대화를 닫고 여는 것과 차단: 머리의 메뉴와, 닫힌 대화를 되돌리는 큰 단추. */
function useTurning(talk: Conversation, state: Conversation["state"], mine: boolean) {
  const t = useTranslations("talks.talk");
  const turn = useTurn(talk.conversation_id);
  const [asking, setAsking] = useState(false);
  const act = (to: Turn) =>
    turn.mutate(to, {
      onSuccess: () => toast(t(`did.${to}`)),
      onError: () => toast(t("turnFailed"), { done: false }),
      onSettled: () => setAsking(false),
    });
  // 의뢰의 담당자는 차단하지 않고, 의뢰를 그만둬요.
  const block = talk.listing &&
    !(state === "blocked" && mine) && {
      label: t(talk.for_a_buyer ? "act.blockBrokerage" : "act.block"),
      onPress: () => (talk.for_a_buyer ? setAsking(true) : act("block")),
    };
  const items: MenuProps["items"] = [
    ...(state === "open"
      ? [{ label: t("act.close"), icon: "close" as const, onPress: () => act("close") }]
      : []),
    ...(block ? [{ ...block, icon: "lock" as const, danger: true }] : []),
  ];
  const undo = state === "blocked" ? "unblock" : "reopen";
  return {
    /** 신고한 자리에서도 할 수 있어요. */
    block: block
      ? { ...block, ...(!talk.for_a_buyer && { label: t("act.blockThem") }) }
      : undefined,
    menu: items.length > 0 && (
      <Menu
        label={t("menu")}
        trigger={<IconButton opens icon="list" label={t("more")} />}
        items={items}
      />
    ),
    back: mine && (state === "closed" || state === "blocked") && (
      <Button
        block
        size="l"
        color="neutral"
        variant="weak"
        loading={turn.isPending}
        onPress={() => act(undo)}
      >
        {t(`act.${undo}`)}
      </Button>
    ),
    ask: asking
      ? {
          title: t("stopAsk.title"),
          description: t("stopAsk.what"),
          onClose: () => setAsking(false),
          children: (
            <Stack gap="8">
              <Button block size="l" loading={turn.isPending} onPress={() => act("block")}>
                {t("stopAsk.stop")}
              </Button>
              <Button
                block
                size="l"
                color="neutral"
                variant="weak"
                onPress={() => setAsking(false)}
              >
                {t("stopAsk.keep")}
              </Button>
            </Stack>
          ),
        }
      : undefined,
  };
}

/** 담당하는 분이 바뀌었다는 말. 중개사무소면 누구로 바뀌었는지도 말해요. */
function useChanged() {
  const t = useTranslations("talks.talk");
  return (to: ConversationAuthor | null) => {
    if (!to) return t("changed");
    const who = to.division ? `${to.name} ${to.division}` : t("sir", { name: to.name });
    // 마지막 글자의 받침. 없거나 ㄹ(8)이 아니면 뒤의 조사가 길어요.
    const last = (who.charCodeAt(who.length - 1) - 0xac00) % 28;
    return t("changedTo", { who, ends: last > 0 && last !== 8 ? "closed" : "open" });
  };
}

const none = () => [];

/**
 * 글들을 말풍선으로. 날이 바뀌는 글과, 담당하는 사람이 바뀐 뒤의 첫 글 위에는 그렇다고 적어요. 바뀐 뒤로 글이 아직
 * 없으면 `unsaid` 예요.
 */
function useBubbles(
  { conversation_id, other: { changed_at, changed_to } }: Conversation,
  lines: readonly Line[],
  page: { readonly more: boolean; readonly other_read: number } | undefined,
  actsOf: ReturnType<typeof useActs>["actsOf"],
  { cardOf, textOf }: Pick<ReturnType<typeof useVisits>, "cardOf" | "textOf">,
): { readonly bubbles: ChatBubble[]; readonly unsaid: boolean } {
  const t = useTranslations("talks");
  /** 여럿이 함께 답하는 중개사무소의 글에는 누가 썼는지가 있어요. */
  const byOf = (author: ConversationAuthor | null) =>
    author ? `${author.name} ${author.division ?? `· ${t("talk.unlisted")}`}` : undefined;
  const dayText = useDay();
  const changedText = useChanged();
  const now = Date.now();
  const changed = changed_at ? Date.parse(changed_at) : Number.POSITIVE_INFINITY;
  const dayName = (at: number) =>
    dayOf(at) === dayOf(now) ? t("today") : dayText(new Date(at).toISOString(), now);
  const refusals = t.raw("talk.notSent") as Record<string, string>;
  // 앞의 글을 아직 안 읽었으면 첫 줄이 바뀐 자리인지 몰라요.
  let before = page?.more ? Number.POSITIVE_INFINITY : Number.NEGATIVE_INFINITY;
  let day: number | undefined;
  const saidOf = (
    said: ConversationMessage,
    photos: readonly ChatPhoto[] = said.photos.map((photo) => photoOf(conversation_id, photo)),
  ) => ({
    text: textOf(said) ?? said.text ?? "",
    card: cardOf(said),
    when: formatClock(said.sent_at),
    by: byOf(said.author),
    mine: said.mine,
    read: said.mine && said.number <= (page?.other_read ?? 0),
    photos: [...photos],
    gone: said.unsent,
    acts: actsOf(said),
  });
  const bubbles = lines.map(({ id, said, text, error, photos }): ChatBubble => {
    const at = said ? Date.parse(said.sent_at) : now;
    const marks = [
      dayOf(at) !== day && dayName(at),
      before <= changed && at > changed && changedText(changed_to),
    ].filter(Boolean);
    day = dayOf(at);
    before = at;
    const mark = marks.length > 0 && { day: marks.join(" · ") };
    if (said) return { id, ...saidOf(said, photos), ...mark };
    const code = refusalOf(error).code;
    return {
      id,
      text,
      photos: [...(photos ?? [])],
      when: "",
      mine: true,
      state: error ? "failed" : "sending",
      why: typeof code === "string" ? refusals[code] : undefined,
      ...mark,
    };
  });
  return { bubbles, unsaid: changed_at !== null && lines.length > 0 && before <= changed };
}
