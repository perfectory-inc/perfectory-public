/** @jsxImportSource @perfectory/ui */
"use client";

import { type MenuProps, MultilineTextField, toast } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useEffect, useEffectEvent, useState } from "react";
import { PHOTOS_MAX, type ReadyPhoto, readyPhoto } from "@/lib/data/talk-photos";

/** 회원 서비스가 받는 가장 긴 글. */
export const TEXT_MAX = 5000;

/** 신고를 다루는 직원 화면이 배포되기 전에는 사진을 받지 않아요. */
export const PHOTOS_OPEN: boolean = false;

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

/** 글을 쓰고 사진을 붙여 보내는 칸. `more` 는 글 말고 보낼 것들이에요. 사진을 아직 줄이는 중이면 다 줄인 뒤에 저절로 가요. */
export function Write({
  onSay,
  photos: open = PHOTOS_OPEN,
  more = [],
}: {
  readonly onSay: (text: string, photos: readonly ReadyPhoto[]) => void;
  readonly photos?: boolean;
  readonly more?: NonNullable<MenuProps["items"]>;
}): React.ReactElement {
  const t = useTranslations("talks");
  const [text, setText] = useState("");
  const [going, setGoing] = useState(false);
  const { picked, clear, onPick, onRemove } = usePicked();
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
      {...(open && {
        photos: {
          picked: picked.map(({ id, ready }) => ({ id, src: ready?.src })),
          onPick,
          onRemove,
          note: t("write.note"),
        },
      })}
    />
  );
}
