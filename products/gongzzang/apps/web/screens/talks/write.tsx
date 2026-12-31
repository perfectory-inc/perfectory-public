/** @jsxImportSource @perfectory/ui */
"use client";

import { type MenuProps, MultilineTextField, toast } from "@perfectory/ui";
import { type ReadyPhoto, usePicked } from "@perfectory/ui/photo";
import { type Ref, useEffect, useImperativeHandle, useRef, useState } from "react";
import { PHOTOS_MAX } from "@/lib/data/talk-photos";
import commonWords from "@/lib/i18n/ko.json";
import talksTalkWords from "@/lib/i18n/messages/talks-talk.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { useKeptText } from "@/lib/kept-text";

const useTranslations = translationsFrom(commonWords, talksTalkWords);

/** 회원 서비스가 받는 가장 긴 글. */
export const TEXT_MAX = 5000;

/** 밖에서 적는 칸에 하는 일. 하고 나면 이어서 적어요. */
export type Writing = {
  /** 말을 넣어요. 적던 글은 그대로 두고 그 뒤에 붙여요. */
  readonly insert: (text: string) => void;
  readonly focus: () => void;
};

type Quote = { readonly who: string; readonly text: string; readonly onRemove: () => void };

/** 글을 쓰고 사진을 붙여 보내는 칸. `more` 는 글 말고 보낼 것들이고, `quote` 는 답하는 글이에요. 사진을 아직 줄이는 중이면 다 줄인 뒤에 저절로 가요. */
export function Write({
  name,
  onSay,
  more = [],
  quote,
  ref,
}: {
  /** 적던 글이 이 창에 남는 이름. */
  readonly name: `gongzzang:${string}`;
  readonly onSay: (text: string, photos: readonly ReadyPhoto[]) => void;
  readonly more?: NonNullable<MenuProps["items"]>;
  readonly quote?: Quote | undefined;
  readonly ref?: Ref<Writing>;
}): React.ReactElement {
  const t = useTranslations("talks");
  const common = useTranslations("common");
  const [text, setText] = useKeptText(name);
  const box = useRef<HTMLTextAreaElement>(null);
  /** 밖에서 칸을 불렀어요. 창이 닫혀 칸이 다시 눌리게 된 다음에 가요. */
  const [called, setCalled] = useState(false);
  useEffect(() => {
    if (!called) return;
    box.current?.focus();
    setCalled(false);
  }, [called]);
  useImperativeHandle(ref, () => {
    const focus = () => setCalled(true);
    return {
      focus,
      insert: (more) => {
        setText((now) => (now.trim() ? `${now}\n${more}` : more).slice(0, TEXT_MAX));
        focus();
      },
    };
  }, [setText]);
  const { send, ...photos } = usePicked({
    most: PHOTOS_MAX,
    onNotPhoto: (name) => toast(common("notPhoto", { name }), { done: false }),
    onTooMany: () => toast(t("write.tooMany", { count: PHOTOS_MAX }), { done: false }),
    onSend: (ready) => {
      if (!text.trim() && ready.length === 0) return;
      onSay(text.trim(), ready);
      setText("");
    },
  });
  return (
    <MultilineTextField
      label={t("talk.write")}
      value={text}
      onChange={setText}
      maxLength={TEXT_MAX}
      onSend={send}
      more={more}
      quote={quote}
      box={box}
      photos={{ ...photos, note: t("write.note") }}
    />
  );
}
