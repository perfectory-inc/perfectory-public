"use client";

import { toast } from "@perfectory/ui";
import { shrink, withoutHeic } from "@perfectory/ui/photo";
import { useRef, useState } from "react";
import { refusalDetail } from "@/lib/api/refusal";
import commonWords from "@/lib/i18n/ko.json";
import sellWords from "@/lib/i18n/messages/sell.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { uploadPhoto } from "@/lib/listings/photos";
import type { Writing } from "./writing";

const useTranslations = translationsFrom(commonWords, sellWords);

/** 이 창에 남기는 작은 그림의 긴 변. 새로 고쳐도 어떤 사진인지 알아봐요. */
const PREVIEW_PX = 320;

const dataUrlOf = (blob: Blob): Promise<string> =>
  new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });

/** 올릴 파일과 작은 그림. */
type Opened = { readonly file: File; readonly src: string };

/** 사진으로 열리지 않으면 던져요. */
async function openPhoto(picked: File): Promise<Opened> {
  const file = await withoutHeic(picked);
  return { file, src: await dataUrlOf(await shrink(file, PREVIEW_PX)) };
}

export interface Uploads {
  /** 올라가는 중인 사진들, 고른 차례대로. */
  readonly waiting: readonly { readonly id: string; readonly src: string }[];
  /** 올라가던 중에 창이 닫혀 남지 않은 사진이 있어요. 다시 고르면 없어져요. */
  readonly lost: boolean;
  readonly add: (files: readonly File[]) => void;
}

/** 고른 사진을 한 장씩 올려요. 다음 물음으로 가도 이어서 올라가요. */
export function useUploads({ draft, change, uploading }: Writing): Uploads {
  const t = useTranslations("sell.photo");
  const common = useTranslations("common");
  const [waiting, setWaiting] = useState<Uploads["waiting"]>([]);
  /** 여는 줄은 올리는 줄을 기다리지 않아요: 열리지 않는 사진은 앞 사진이 올라가는 동안에 말해요. */
  const opening = useRef<Promise<unknown>>(Promise.resolve());
  const sending = useRef(Promise.resolve());
  const say = (text: string) => toast(text, { done: false });
  const done = (id: string) => {
    setWaiting((now) => now.filter((photo) => photo.id !== id));
    uploading((now) => now - 1);
  };
  const open = async (id: string, picked: File) => {
    const opened = await openPhoto(picked).catch(() => undefined);
    if (opened) {
      const { src } = opened;
      setWaiting((now) => now.map((photo) => (photo.id === id ? { id, src } : photo)));
    } else {
      say(common("notPhoto", { name: picked.name }));
      done(id);
    }
    return opened;
  };
  const send = async (id: string, name: string, { file, src }: Opened) => {
    try {
      const key = await uploadPhoto(file);
      change((now) =>
        now.photos.some((other) => other.key === key)
          ? now
          : { ...now, photos: [...now.photos, { key, src }] },
      );
    } catch (error) {
      say(t("failedOf", { name, why: refusalDetail(error, t("failed")) }));
    }
    done(id);
  };
  return {
    waiting,
    lost: (draft.uploading ?? 0) > waiting.length,
    add: (files) => {
      const added = files.map((file) => ({ id: crypto.randomUUID(), file }));
      setWaiting((now) => [...now, ...added.map(({ id }) => ({ id, src: "" }))]);
      uploading(() => waiting.length + added.length);
      for (const { id, file } of added) {
        const opened = opening.current.then(() => open(id, file));
        opening.current = opened;
        sending.current = sending.current.then(async () => {
          const photo = await opened;
          if (photo) await send(id, file.name, photo);
        });
      }
    },
  };
}
