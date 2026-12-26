"use client";

import { toast } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useRef, useState } from "react";
import { refusalDetail } from "@/lib/api/refusal";
import { shrink } from "@/lib/data/business";
import { uploadPhoto } from "@/lib/listings/photos";
import type { Photo } from "@/lib/listings/schema";
import { withoutHeic } from "@/lib/media/heic";
import type { Writing } from "./writing";

/** 이 창에 남기는 작은 그림의 긴 변. 새로 고쳐도 어떤 사진인지 알아봐요. */
const PREVIEW_PX = 320;

const dataUrlOf = (blob: Blob): Promise<string> =>
  new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });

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
  const [waiting, setWaiting] = useState<Uploads["waiting"]>([]);
  const line = useRef(Promise.resolve());
  const one = async (id: string, picked: File) => {
    try {
      const file = await withoutHeic(picked);
      // 브라우저가 못 그리는 사진도 받을지는 서비스가 정해요.
      const src = await shrink(file, PREVIEW_PX)
        .then(dataUrlOf)
        .catch(() => "");
      setWaiting((now) => now.map((photo) => (photo.id === id ? { id, src } : photo)));
      const key = await uploadPhoto(file);
      const photo: Photo = { key, src };
      change((now) =>
        now.photos.some((other) => other.key === key)
          ? now
          : { ...now, photos: [...now.photos, photo] },
      );
    } catch (error) {
      const why = refusalDetail(error, t("failed"));
      toast(t("failedOf", { name: picked.name, why }), { done: false });
    }
    setWaiting((now) => now.filter((photo) => photo.id !== id));
    uploading((now) => now - 1);
  };
  return {
    waiting,
    lost: (draft.uploading ?? 0) > waiting.length,
    add: (files) => {
      const added = files.map((file) => ({ id: crypto.randomUUID(), file }));
      setWaiting((now) => [...now, ...added.map(({ id }) => ({ id, src: "" }))]);
      uploading(() => waiting.length + added.length);
      for (const { id, file } of added) line.current = line.current.then(() => one(id, file));
    },
  };
}
