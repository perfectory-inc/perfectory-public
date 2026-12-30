// What the 대화 screens say about a conversation with a member.
import { formatClock, formatDay, formatTime, koreaToday } from "@perfectory/korean";
import type { ChatBubble, ChatPhoto } from "@perfectory/ui";
import type { ReadyPhoto } from "@perfectory/ui/photo";

import { ApiError, type Conversation, type ConversationMessage } from "../api/client";
import { SIDE, sideOf } from "./deals";
import { CATEGORY_LABEL } from "./listingReview";
import { noRight, refusal } from "./refusal";

/** A message that one being written answers. */
export interface Quoted {
  number: number;
  who: string;
  text: string;
}

/** A message of this screen that the server has not taken yet. `id` goes with every try, so it is written once. */
export interface Outgoing {
  id: string;
  text: string;
  /** The message it answers. */
  quote?: Quoted | undefined;
  photos: ReadyPhoto[];
  at: string;
  state: "sending" | "failed";
  /** Why trying again would not help. */
  why?: string | undefined;
}

export const listingName = ({ address, category }: NonNullable<Conversation["listing"]>): string =>
  `${address ?? "주소 모름"} ${CATEGORY_LABEL[category as keyof typeof CATEGORY_LABEL] ?? "매물"}`;

/** Who the other side is, what they are in it, what it is about and where it opens: a request's is on the request's own screen. */
export function talkOf({ conversation_id, for_a_buyer, listing, request, other }: Conversation): {
  who: string;
  role: string;
  about: string;
  href: string;
} {
  if (request && !listing) {
    return { who: "의뢰한 회원", role: "", about: `${SIDE[sideOf(request.purpose)]} 의뢰 ${request.number}`, href: `/deals/${request.request_id}` };
  }
  return {
    who: other.name ?? "탈퇴한 회원",
    role: for_a_buyer ? "매물을 올린 분" : "매물을 물어본 분",
    about: listing ? listingName(listing) : "",
    href: `/talks/${conversation_id}`,
  };
}

/** Who wrote a message of a side where several answer. */
export const authorText = ({ name, division }: NonNullable<ConversationMessage["author"]>): string =>
  `${name} ${division ?? "· 중개사 명부 확인 전"}`;

const VISIT = { proposed: "방문 약속 제안", agreed: "방문 약속 수락", cancelled: "방문 약속 취소" } as const;

/** What a message says. One about a visit says what it did: only a proposal has words of its own, the place. */
export const saidText = ({ text, visit, listing }: Pick<ConversationMessage, "text" | "visit" | "listing">): string =>
  [visit && `${VISIT[visit.step]}: ${formatTime(visit.starts_at)}`, listing && `매물: ${listingName(listing)}`, text]
    .filter(Boolean)
    .join(" · ");

const GONE = "지운 글이에요";
/** The message another answers, in a line. */
const repliedText = ({ text, photos, listing, unsent }: NonNullable<ConversationMessage["reply_to"]>): string =>
  unsent ? GONE : text || (listing ? "매물" : photos > 0 ? `사진 ${photos}장` : "방문 약속");

const OURS = "우리 쪽";
export const quoted = (message: ConversationMessage, who: string): Quoted => ({
  number: message.number,
  who: message.mine ? OURS : who,
  text: saidText(message) || `사진 ${message.photos.length}장`,
});

/** The part of `text` around the first of `words`, for a line of a list. */
export function around(text: string, words: string): string {
  const from = Math.max(0, text.toLowerCase().indexOf(words.toLowerCase()) - 30);
  return `${from > 0 ? "…" : ""}${text.slice(from, from + 120)}${text.length > from + 120 ? "…" : ""}`;
}

/** Where a photo is, small in the bubble and large when it is opened. */
export type PhotoAt = (photo: string, size: "small" | "large") => string;
export const photosOf = (photos: ConversationMessage["photos"], at: PhotoAt): ChatPhoto[] =>
  photos.map(({ photo_id, width, height }) => ({ id: photo_id, src: at(photo_id, "small"), large: at(photo_id, "large"), width, height }));

/** Whether the one who wrote a message may still take it back: within a day, and not an answer about a visit. */
export const mayTakeBack = ({ by_me, unsent, sent_at, visit }: ConversationMessage): boolean =>
  by_me && !unsent && (!visit || visit.step === "proposed") && Date.now() - Date.parse(sent_at) < 86_400_000;

/** Told of each message in turn, answers with its time and, when a day starts with it, that day. */
export function saidAt(): (at: string) => Pick<ChatBubble, "when" | "day"> {
  const today = koreaToday();
  let before = "";
  return (at) => {
    const when = formatClock(at);
    const on = koreaToday(new Date(at));
    if (on === before) return { when };
    before = on;
    return { when, day: on === today ? "오늘" : formatDay(at) };
  };
}

/** The messages as they are shown, then those on their way. `wrote` is what this screen wrote as one: it keeps its place and the photos already here. */
export function bubbles(
  messages: ConversationMessage[],
  otherRead: number,
  outgoing: Outgoing[],
  wrote: (number: number) => Outgoing | undefined,
  photo: PhotoAt,
  { actsOf, cardOf, who }: {
    actsOf: (message: ConversationMessage) => NonNullable<ChatBubble["acts"]>;
    cardOf: (message: ConversationMessage) => ChatBubble["card"];
    who: string;
  },
): ChatBubble[] {
  const at = saidAt();
  const gone = new Set(messages.filter(({ unsent }) => unsent).map(({ number }) => number));
  return [
    ...messages.map((message) => {
      const card = cardOf(message);
      const own = wrote(message.number);
      return {
        id: own?.id ?? String(message.number),
        text: card ? "" : saidText(message),
        card,
        quote: message.reply_to ? { who: message.reply_to.mine ? OURS : who, text: repliedText(message.reply_to) } : undefined,
        photos: message.unsent ? [] : (own?.photos ?? photosOf(message.photos, photo)),
        gone: message.unsent,
        acts: actsOf(message),
        mine: message.mine,
        read: message.mine && message.number <= otherRead,
        by: message.author ? authorText(message.author) : undefined,
        ...at(message.sent_at),
      };
    }),
    ...outgoing.map(({ at: wrote, quote, ...said }) => ({
      ...said,
      quote: quote && (gone.has(quote.number) ? { ...quote, text: GONE } : quote),
      mine: true,
      ...at(wrote),
    })),
  ];
}

/** What was said last, for a line of a list; null while the member has yet to agree again. */
export function lastText({ text, visit, listing, photos, unsent, mine }: NonNullable<Conversation["last_message"]>): string | null {
  if (text === null) return null;
  const said = unsent ? "지운 글" : [saidText({ text, visit, listing: null }), listing && "매물", photos > 0 && `사진 ${photos}장`].filter(Boolean).join(" · ");
  return `${mine ? "보낸 글: " : ""}${said.length > 80 ? `${said.slice(0, 80)}…` : said}`;
}

/** Why nothing can be written now; an open conversation has no such reason. */
export const SHUT: Record<Exclude<Conversation["state"], "open">, string> = {
  closed: "닫힌 대화입니다. 글을 보낼 수 없습니다.",
  blocked: "차단된 대화입니다. 글을 보낼 수 없습니다.",
  paused: "지금은 글을 보낼 수 없습니다. 의뢰가 끝났거나, 상대가 답할 수 없는 상태입니다.",
};

const REASON: Record<string, string> = {
  consent_required: "회원이 다시 동의할 때까지 대화를 볼 수 없습니다.",
  no_such_conversation: "없는 대화입니다.",
  conversation_closed: SHUT.closed,
  conversation_blocked: SHUT.blocked,
  conversation_paused: SHUT.paused,
  unsend_too_late: "보낸 지 24시간이 지나 지울 수 없습니다.",
  visit_over: "이미 바뀌었거나 시간이 지난 약속입니다.",
  no_such_visit: "없는 약속입니다.",
  own_visit: "상대의 답을 기다리는 제안입니다.",
  visit_invalid: "지난 때이거나 1년보다 먼 날입니다. 다시 골라 주세요.",
  no_such_message: "이미 없는 글입니다.",
  not_a_photo: "사진으로 열리지 않는 파일입니다. 다른 사진을 골라 주세요.",
  message_invalid: "글이 너무 깁니다. 5,000자까지 보낼 수 있습니다.",
};

/** Why trying the same again would be refused the same; nothing when it may go through. `answers`: it was sent as an answer to another. */
export function talkRefused(error: Error, answers = false): string | undefined {
  if (!(error instanceof ApiError)) return undefined;
  if (answers && error.reason === "no_such_message") return "답하려던 글이 지워져 보낼 수 없습니다.";
  if (error.status === 413) return "사진이 너무 큽니다. 한 장에 10MB까지 보낼 수 있습니다.";
  return REASON[error.reason ?? ""] ?? (error.status === 403 ? "의뢰 담당만 할 수 있습니다. 관리자에게 권한을 받아 주세요." : undefined);
}

export const talkRefusal = (error: Error): string => talkRefused(error) ?? refusal(error, { 404: "없는 대화입니다." });

/** Why the conversations could not be read. */
export const talkUnread = (error: Error): string => refusal(error, { ...REASON, 403: noRight("대화를 볼"), 404: "없는 대화입니다." });
