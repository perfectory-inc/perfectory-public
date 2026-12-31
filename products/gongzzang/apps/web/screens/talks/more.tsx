/** @jsxImportSource @perfectory/ui */
"use client";

import type { Conversation, ConversationListing } from "@perfectory/platform/member";
import { type MenuProps, type PanelQuestion, Skeleton } from "@perfectory/ui";
import dynamic from "next/dynamic";
import { useState } from "react";
import talksTalkWords from "@/lib/i18n/messages/talks-talk.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";

const useTranslations = translationsFrom(talksTalkWords);

const loading = () => <Skeleton size="block" />;
// 누르기 전에는 없어도 되는 창들이에요.
const Offers = dynamic(() => import("./more-asks").then((loaded) => loaded.Offers), { loading });
const MyPhone = dynamic(() => import("./more-asks").then((loaded) => loaded.MyPhone), { loading });
const Replies = dynamic(() => import("./more-asks").then((loaded) => loaded.Replies), { loading });
const Reply = dynamic(() => import("./more-asks").then((loaded) => loaded.Reply), { loading });

/** `reply`: 자주 쓰는 말 하나를 적는 중. `at` 이 없으면 새로 적어요. */
type Asked =
  | { readonly to: "offer" | "phone" | "replies" }
  | { readonly to: "reply"; readonly at?: number };

/** 글 말고 보내는 것들: 내 매물, 내 전화번호, 자주 쓰는 말. */
export function useMore(
  talk: Conversation,
  {
    onOffer,
    onSay,
    onWrite,
  }: {
    readonly onOffer: (listing: ConversationListing) => void;
    /** 바로 보내요. */
    readonly onSay: (text: string) => void;
    /** 적는 칸에 넣어요. */
    readonly onWrite: (text: string) => void;
  },
) {
  const t = useTranslations("talks");
  const [asked, setAsked] = useState<Asked>();
  const onClose = () => setAsked(undefined);
  const once =
    <T,>(act: (of: T) => void) =>
    (of: T) => {
      act(of);
      onClose();
    };

  // 우리 매물을 보고 연락한 분에게만 다른 매물을 보여요. 직원의 화면에는 아직 매물 카드가 없어요.
  const offers = talk.listing !== null && talk.other.kind === "member";
  const more: NonNullable<MenuProps["items"]> = [
    ...(offers
      ? [
          {
            label: t("offer.menu"),
            icon: "factory" as const,
            onPress: () => setAsked({ to: "offer" }),
          },
        ]
      : []),
    { label: t("phone.menu"), icon: "phone", onPress: () => setAsked({ to: "phone" }) },
    { label: t("replies.title"), icon: "document", onPress: () => setAsked({ to: "replies" }) },
  ];

  const questions = (of: Asked): PanelQuestion => {
    switch (of.to) {
      case "offer":
        return {
          title: t("offer.ask"),
          description: t("offer.what"),
          onClose,
          children: <Offers but={talk.listing?.listing_id} onPick={once(onOffer)} />,
        };
      case "phone":
        return {
          title: t("phone.ask"),
          description: t("phone.what"),
          onClose,
          children: <MyPhone onSend={once(onSay)} />,
        };
      case "replies":
        return {
          title: t("replies.title"),
          description: t("replies.what"),
          onClose,
          children: (
            <Replies
              onPick={once(onWrite)}
              onWrite={(at) => setAsked({ to: "reply", ...(at !== undefined && { at }) })}
            />
          ),
        };
      case "reply":
        return {
          title: t(of.at === undefined ? "replies.add" : "replies.change"),
          onClose: () => setAsked({ to: "replies" }),
          children: (
            <Reply key={of.at ?? "new"} at={of.at} onDone={() => setAsked({ to: "replies" })} />
          ),
        };
    }
  };
  return { more, ask: asked && questions(asked) };
}
