/** @jsxImportSource @perfectory/ui */
"use client";

import { type MenuProps, MultilineTextField, toast } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { type Ref, useEffect, useEffectEvent, useImperativeHandle, useRef, useState } from "react";
import { PHOTOS_MAX, type ReadyPhoto, readyPhoto } from "@/lib/data/talk-photos";
import { useKeptText } from "@/lib/kept-text";

/** 회원 서비스가 받는 가장 긴 글. */
export const TEXT_MAX = 5000;

type Picked = { readonly id: string; readonly ready?: ReadyPhoto };

/** 고른 사진들. 줄이는 동안에도 자리가 보이고, 열리지 않는 것은 빠져요. */
function usePicked() {
  const t = useTranslations("talks.write");
  const [picked, setPicked] = useState<readonly Picked[]>([]);
  const add = async (id: string, file: File) => {
    try {
      const ready = { ...(await readyPhoto(file)), id };
      setPicked((now) => now.map((each) => (each.id === id ? { id, ready } : each)));
    } catch {
      toast(t("notPhoto", { name: file.name }), { done: false });
      setPicked((now) => now.filter((each) => each.id !== id));
    }
  };
  return {
    picked,
    clear: () => setPicked([]),
    onPick: (files: File[]) => {
      const room = files.slice(0, PHOTOS_MAX - picked.length);
      if (room.length < files.length) toast(t("tooMany", { count: PHOTOS_MAX }), { done: false });
      const added = room.map((file) => ({ id: crypto.randomUUID(), file }));
      setPicked((now) => [...now, ...added.map(({ id }) => ({ id }))]);
      for (const { id, file } of added) void add(id, file);
    },
    onRemove: (id: string) => {
      const src = picked.find((each) => each.id === id)?.ready?.src;
      if (src) URL.revokeObjectURL(src);
      setPicked((now) => now.filter((each) => each.id !== id));
    },
  };
}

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
  const [text, setText] = useKeptText(name);
  const [going, setGoing] = useState(false);
  const { picked, clear, onPick, onRemove } = usePicked();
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
  const all = picked.flatMap(({ ready }) => ready ?? []);
  const waits = all.length < picked.length;
  const go = useEffectEvent(() => {
    setGoing(false);
    if (!text.trim() && all.length === 0) return;
    onSay(text.trim(), all);
    setText("");
    clear();
  });
  useEffect(() => {
    if (going && !waits) go();
  }, [going, waits]);
  return (
    <MultilineTextField
      label={t("talk.write")}
      value={text}
      onChange={setText}
      maxLength={TEXT_MAX}
      onSend={() => setGoing(true)}
      more={more}
      quote={quote}
      box={box}
      photos={{
        picked: picked.map(({ id, ready }) => ({ id, src: ready?.src })),
        onPick,
        onRemove,
        note: t("write.note"),
      }}
    />
  );
}
