/** @jsxImportSource @perfectory/ui */
"use client";

import { formatClock } from "@perfectory/korean";
import type {
  Conversation,
  ConversationAuthor,
  ConversationMessage,
  ConversationMessages,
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
import { useRead } from "@perfectory/ui/read";
import dynamic from "next/dynamic";
import { useTranslations } from "next-intl";
import { Activity, type ReactNode, useRef, useState } from "react";
import { notDone } from "@/lib/api/not-done";
import { refusalOf } from "@/lib/api/refusal";
import { photoOf } from "@/lib/data/talk-photos";
import { type Line, type Turn, talkQuery, useSaid, useTurn } from "@/lib/data/talks";
import { wordOf } from "@/lib/i18n/word-of";
import { ROUTES } from "@/lib/routes";
import { useMembership } from "../frame/member";
import { ComingPanel, ReadPanel } from "../frame/read-panel";
import { useWayOut } from "../me/way-out";
import { dayOf, useDay } from "../notifications/when";
import { About, Offered } from "./about";
import { useActs } from "./acts";
import { useMore } from "./more";
import { type Replied, repliedOf, useQuoteOf } from "./quote";
import { useVisits } from "./visit";
import { useOther } from "./who";
import { Write, type Writing } from "./write";

// 찾지 않는 동안에는 없어도 돼요.
const FindIn = dynamic(() => import("./find-in").then((loaded) => loaded.FindIn), {
  loading: Finding,
});
function Finding() {
  const t = useTranslations("talks.findIn");
  return <ComingPanel title={t("title")} way={useWayOut(undefined, ROUTES.me.contact)} />;
}

/** `/me/contact/<번호>`: 대화 하나. 글을 읽고 쓰고, 닫거나 차단해요. */
export function Talk({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("talks.talk");
  const way = useWayOut(undefined, ROUTES.me.contact);
  return (
    <ReadPanel
      title={t("title")}
      way={way}
      read={useRead(talkQuery(id))}
      none={{ title: t("gone"), what: t("goneWhat") }}
    >
      {(talk) => <Open key={id} talk={talk} way={way} />}
    </ReadPanel>
  );
}

interface Opened {
  readonly talk: Conversation;
  readonly way: ReturnType<typeof useWayOut>;
}

function Open(opened: Opened) {
  const { talk, way } = opened;
  const { name } = useOther()(talk);
  const said = useSaid(talk.conversation_id);
  return (
    <ReadPanel title={name} way={way} read={said.read}>
      {(page) => <Talking {...opened} name={name} said={said} page={page} />}
    </ReadPanel>
  );
}

function Talking({
  talk,
  way,
  name,
  said: { lines, typing, onTyping, earlier, reach, say, again },
  page,
}: Opened & {
  /** 상대. */
  readonly name: string;
  readonly said: ReturnType<typeof useSaid>;
  readonly page: ConversationMessages;
}) {
  const t = useTranslations("talks.talk");
  const { state, mine_to_open: mine } = page;
  const suspended = useMembership()?.state === "suspended";
  const { watching, why } = shutOf(page, suspended);
  const turning = useTurning(talk, state, mine);
  const acts = useActs(talk, watching ? undefined : turning.block);
  const open = !watching && state === "open";
  const visits = useVisits(talk, lines, page.visits, open);
  const writing = useRef<Writing>(null);
  const more = useMore(talk, {
    onOffer: (listing) => say("", [], { listing }),
    onSay: say,
    onWrite: (text) => writing.current?.insert(text),
  });
  const reply = useReply(name, open, () => writing.current?.focus());
  const find = useFind(reach, lines);
  const actsOf = (said: ConversationMessage) => [
    ...reply.actsOf(said),
    ...(suspended ? [] : acts.actsOf(said)),
  ];
  const { bubbles, unsaid } = useBubbles(talk, lines, page, actsOf, visits);
  const talking = (
    <Panel
      label={t("of", { who: name })}
      title={name}
      {...way}
      actions={<Head onFind={find.start} items={watching ? [] : turning.items} />}
      ask={acts.ask ?? visits.ask ?? (open ? more.ask : undefined) ?? turning.ask}
      note={(why || unsaid) && <Notes why={why} unsaid={unsaid} />}
      footer={
        !watching &&
        (open ? (
          <Write
            ref={writing}
            name={`gongzzang:talk:${talk.conversation_id}`}
            onSay={(text, photos) => {
              say(text, photos, { reply: reply.to });
              reply.stop();
            }}
            onTyping={onTyping}
            more={[...visits.more, ...more.more]}
            quote={reply.quote}
          />
        ) : (
          turning.back
        ))
      }
    >
      <ChatBubbles
        who={name}
        items={bubbles}
        onResend={again}
        found={find.found}
        typing={typing}
        about={<Top of={talk}>{visits.coming}</Top>}
        none={t(talk.listing ? "helloHint" : "ask")}
        {...(page.more && {
          earlier: { onLoad: earlier.load, failed: earlier.failed },
        })}
      />
    </Panel>
  );
  return (
    <>
      {/* 찾는 동안에도 적던 글과 고른 사진은 남아 있어요. */}
      <Activity mode={find.finding ? "hidden" : "visible"}>{talking}</Activity>
      {find.finding && (
        <FindIn
          id={talk.conversation_id}
          name={name}
          going={reach.isPending}
          onGo={find.go}
          {...way}
          onBack={find.stop}
        />
      )}
    </>
  );
}

/** 머리의 메뉴: 글 찾기는 읽기만 하는 분도 해요. */
function Head({
  onFind,
  items,
}: {
  readonly onFind: () => void;
  readonly items: NonNullable<MenuProps["items"]>;
}) {
  const t = useTranslations("talks.talk");
  return (
    <Menu
      label={t("menu")}
      trigger={<IconButton opens icon="list" label={t("more")} />}
      items={[{ label: t("find"), icon: "search", onPress: onFind }, ...items]}
    />
  );
}

/** 대화 맨 위: 무엇에 대한 대화인지와, 정해진 약속(`children`). */
function Top({ of, children }: { readonly of: Conversation; readonly children: ReactNode }) {
  const t = useTranslations("talks.talk");
  return (
    <Stack gap="8">
      <About of={of} />
      {children}
      {of.for_a_buyer && (
        <Text as="p" typography="caption" color="secondary">
          {t("forBuyer")}
        </Text>
      )}
    </Stack>
  );
}

/** 글 하나에 답하기: 글마다의 할 일과, 적는 칸 위에 보이는 답하는 글. */
function useReply(name: string, open: boolean, onReply: () => void) {
  const t = useTranslations("talks");
  const quoteOf = useQuoteOf(name);
  const [to, setTo] = useState<Replied>();
  const stop = () => setTo(undefined);
  const reply = (said: ConversationMessage) => {
    setTo(repliedOf(said));
    onReply();
  };
  return {
    to,
    stop,
    actsOf: (said: ConversationMessage): NonNullable<ChatBubble["acts"]> =>
      open && !said.unsent
        ? [{ label: t("reply"), icon: "reply", onPress: () => reply(said) }]
        : [],
    quote: to && { ...quoteOf(to), onRemove: stop },
  };
}

/** 이 대화에서 글 찾기: 고른 글까지 지난 글을 읽고 나서 그 자리로 가요. */
function useFind(reach: ReturnType<typeof useSaid>["reach"], lines: readonly Line[]) {
  const t = useTranslations("talks.findIn");
  const [finding, setFinding] = useState(false);
  const [number, setNumber] = useState<number>();
  return {
    finding,
    found: lines.find(({ said }) => said && said.number === number)?.id,
    start: () => {
      setNumber(undefined);
      setFinding(true);
    },
    stop: () => setFinding(false),
    go: (number: number) =>
      reach.mutate(number, {
        onSuccess: () => {
          setNumber(number);
          setFinding(false);
        },
        onError: (error) => toast(notDone(error, t("failed")), { done: false }),
      }),
  };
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
      onError: (error) => toast(notDone(error, t("turnFailed")), { done: false }),
      onSettled: () => setAsking(false),
    });
  // 의뢰의 담당자는 차단하지 않고, 의뢰를 그만둬요.
  const block = talk.listing &&
    !(state === "blocked" && mine) && {
      label: t(talk.for_a_buyer ? "act.blockBrokerage" : "act.block"),
      onPress: () => (talk.for_a_buyer ? setAsking(true) : act("block")),
    };
  const items: NonNullable<MenuProps["items"]> = [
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
    items,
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

/**
 * 글들을 말풍선으로. 날이 바뀌는 글과, 담당하는 사람이 바뀐 뒤의 첫 글 위에는 그렇다고 적어요. 바뀐 뒤로 글이 아직
 * 없으면 `unsaid` 예요.
 */
function useBubbles(
  talk: Conversation,
  lines: readonly Line[],
  page: ConversationMessages,
  actsOf: (said: ConversationMessage) => NonNullable<ChatBubble["acts"]>,
  { cardOf, textOf }: Pick<ReturnType<typeof useVisits>, "cardOf" | "textOf">,
): { readonly bubbles: ChatBubble[]; readonly unsaid: boolean } {
  const t = useTranslations("talks");
  const {
    conversation_id,
    other: { changed_at, changed_to },
  } = talk;
  const quoteOf = useQuoteOf(useOther()(talk).name);
  /** 여럿이 함께 답하는 중개사무소의 글에는 누가 썼는지가 있어요. */
  const byOf = (author: ConversationAuthor | null) =>
    author ? `${author.name} ${author.division ?? `· ${t("talk.unlisted")}`}` : undefined;
  const dayText = useDay();
  const changedText = useChanged();
  const now = Date.now();
  const changed = changed_at ? Date.parse(changed_at) : Number.POSITIVE_INFINITY;
  const dayName = (at: number) =>
    dayOf(at) === dayOf(now) ? t("today") : dayText(new Date(at).toISOString(), now);
  // 앞의 글을 아직 안 읽었으면 첫 줄이 바뀐 자리인지 몰라요.
  let before = page.more ? Number.POSITIVE_INFINITY : Number.NEGATIVE_INFINITY;
  let day: number | undefined;
  const saidOf = (
    said: ConversationMessage,
    photos: readonly ChatPhoto[] = said.photos.map((photo) => photoOf(conversation_id, photo)),
  ) => ({
    text: textOf(said) ?? said.text ?? "",
    card: said.listing && !said.unsent ? <Offered listing={said.listing} /> : cardOf(said),
    quote: said.reply_to && !said.unsent ? quoteOf(said.reply_to) : undefined,
    when: formatClock(said.sent_at),
    by: byOf(said.author),
    mine: said.mine,
    read: said.mine && said.number <= page.other_read,
    photos: [...photos],
    gone: said.unsent,
    acts: actsOf(said),
  });
  const bubbles = lines.map(({ id, said, photos, ...saying }): ChatBubble => {
    const at = said ? Date.parse(said.sent_at) : now;
    const marks = [
      dayOf(at) !== day && dayName(at),
      before <= changed && at > changed && changedText(changed_to),
    ].filter(Boolean);
    day = dayOf(at);
    before = at;
    const mark = marks.length > 0 && { day: marks.join(" · ") };
    if (said) return { id, ...saidOf(said, photos), ...mark };
    const { text = "", error, listing, reply } = saying;
    const code = refusalOf(error).code;
    return {
      id,
      text,
      photos: [...(photos ?? [])],
      card: listing && <Offered listing={listing} />,
      quote: reply && quoteOf(reply),
      when: "",
      mine: true,
      state: error ? "failed" : "sending",
      why: wordOf(t, `talk.notSent.${code}`),
      ...mark,
    };
  });
  return { bubbles, unsaid: changed_at !== null && lines.length > 0 && before <= changed };
}
