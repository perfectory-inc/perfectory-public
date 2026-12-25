// What the 대화 screens say about a conversation with a member.
import { formatClock, formatDay, koreaToday } from "@perfectory/korean";
import type { ChatBubble } from "@perfectory/ui";

import { ApiError, type Conversation, type ConversationMessage } from "../api/client";
import { SIDE, sideOf } from "./deals";
import { CATEGORY_LABEL } from "./listingReview";

/** A message of this screen that the server has not taken yet. `id` goes with every try, so it is written once. */
export interface Outgoing {
  id: string;
  text: string;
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
    return { who: "의뢰한 회원", role: "", about: `${SIDE[sideOf(request.purpose)]} 의뢰 ${request.number}`, href: `#/deals/${request.request_id}` };
  }
  return {
    who: other.name ?? "탈퇴한 회원",
    role: for_a_buyer ? "매물을 올린 분" : "매물을 물어본 분",
    about: listing ? listingName(listing) : "",
    href: `#/talks/${conversation_id}`,
  };
}

/** Who wrote a message of a side where several answer. */
export const authorText = ({ name, division }: NonNullable<ConversationMessage["author"]>): string =>
  `${name} ${division ?? "· 중개사 명부 확인 전"}`;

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

/** The messages as they are shown, then those on their way. `idOf` keeps the place of one that this screen wrote. */
export function bubbles(
  messages: ConversationMessage[],
  otherRead: number,
  outgoing: Outgoing[],
  idOf: (number: number) => string,
): ChatBubble[] {
  const at = saidAt();
  return [
    ...messages.map(({ number, mine, author, text, sent_at }) => ({
      id: idOf(number),
      text,
      mine,
      read: mine && number <= otherRead,
      by: author ? authorText(author) : undefined,
      ...at(sent_at),
    })),
    ...outgoing.map(({ at: wrote, ...said }) => ({ ...said, mine: true, ...at(wrote) })),
  ];
}

/** The start of what was said last, for a line of a list. */
export const brief = (text: string): string => (text.length > 80 ? `${text.slice(0, 80)}…` : text);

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
  message_invalid: "글이 너무 깁니다. 5,000자까지 보낼 수 있습니다.",
};

/** Why trying the same again would be refused the same; nothing when it may go through. */
export function talkRefused(error: Error): string | undefined {
  if (!(error instanceof ApiError)) return undefined;
  return REASON[error.reason ?? ""] ?? (error.status === 403 ? "의뢰 담당만 할 수 있습니다. 관리자에게 권한을 받아 주세요." : undefined);
}

export const talkRefusal = (error: Error): string => talkRefused(error) ?? "서버가 답하지 않았습니다. 잠시 뒤 다시 하세요.";
