"use client";

import type { ConversationMessage, RepliedMessage } from "@perfectory/platform/member";
import talksWords from "@/lib/i18n/messages/talks.ko.json";
import talksTalkWords from "@/lib/i18n/messages/talks-talk.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";

const useTranslations = translationsFrom(talksWords, talksTalkWords);

/** 답하는 글: 받은 글의 `reply_to` 와 같은 모양이에요. */
export type Replied = RepliedMessage;

/** 회원 서비스가 답한 글에 싣는 앞머리의 길이. */
const HEAD = 100;

/** 이 글에 답할 때 그 글의 앞머리. */
export const repliedOf = ({
  number,
  mine,
  text,
  photos,
  listing,
  unsent,
}: ConversationMessage): Replied => ({
  number,
  mine,
  text: text.slice(0, HEAD),
  photos: photos.length,
  listing: listing !== null,
  unsent,
});

/** 답하는 글을 누구의 무슨 글인지로. 글이 없으면 무엇을 보낸 글인지 말해요. */
export function useQuoteOf(name: string): (of: Replied) => { who: string; text: string } {
  const t = useTranslations("talks");
  const wordsOf = ({ text, photos, listing, unsent }: Replied) => {
    if (unsent) return t("unsent");
    if (text) return text;
    if (listing) return t("offer.title");
    return photos > 0 ? t("photos", { count: photos }) : t("visit.title");
  };
  return (of) => ({ who: of.mine ? t("me") : name, text: wordsOf(of) });
}
