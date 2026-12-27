"use client";

import { useEffect, useEffectEvent, useState, useSyncExternalStore } from "react";
import type { ChatPhoto } from "./parts/ChatBubbles";

const HEIC = "image/heic,image/heif,.heic,.heif";
const unchanging = () => () => {};

/** 사진을 받는 칸이 고르게 할 것: 아이폰의 HEIC 도. 사파리에는 알리지 않는다. 스스로 JPEG 을 주다가도, 알리면 HEIC 를 준다. */
export function usePhotoAccept(accept: string): string {
  const apple = useSyncExternalStore(
    unchanging,
    () => navigator.vendor.startsWith("Apple"),
    () => true,
  );
  return apple ? accept : `${accept},${HEIC}`;
}

/** HEIC 사진은 바로 선 JPEG 으로, 찍은 곳은 빼고. 다른 파일은 그대로. */
export async function withoutHeic(file: File): Promise<File> {
  // 파일의 첫머리로 안다. 윈도우는 .heic 의 형식을 모르고, 메신저는 .jpg 라고 부르기도 한다.
  if (!/^ftyp(he[iv]|mif1|msf1)/.test(await file.slice(4, 12).text())) return file;
  // 3 MB 라서 그런 사진을 고른 사람만 받는다.
  const { heicTo } = await import("heic-to/csp");
  const jpeg = await heicTo({ blob: file, type: "image/jpeg", quality: 0.9 });
  return new File([jpeg], file.name.replace(/\.\w+$/, ".jpg"), { type: "image/jpeg" });
}

/** 이보다 긴 변의 사진은 줄여 보낸다. 서류의 글자도 이 크기로 충분히 읽힌다. */
const LONGEST_EDGE_PX = 2400;

/** 사진의 긴 변을 `longest` 로 줄인 JPEG(휴대폰 사진은 수 MB). 사진으로 열리지 않으면 던진다. */
export async function shrink(file: File, longest = LONGEST_EDGE_PX): Promise<Blob> {
  const bitmap = await createImageBitmap(file);
  const scale = Math.min(1, longest / Math.max(bitmap.width, bitmap.height));
  if (scale === 1) {
    bitmap.close();
    return file;
  }
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(bitmap.width * scale);
  canvas.height = Math.round(bitmap.height * scale);
  canvas.getContext("2d")?.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  bitmap.close();
  return new Promise((resolve, reject) =>
    canvas.toBlob(
      (blob) => (blob ? resolve(blob) : reject(new Error("the photo did not shrink"))),
      "image/jpeg",
      0.9,
    ),
  );
}

/**
 * 고른 서류를 올릴 모양으로: PDF 는 그대로, 사진은 줄여서, 이름은 고른 그대로. 열리지 않으면 던진다.
 * PDF 인지는 서버처럼 첫머리로 안다. 이름과 형식은 틀릴 수 있다.
 */
export async function openPaper(picked: File): Promise<File> {
  if ((await picked.slice(0, 5).text()) === "%PDF-") return picked;
  const photo = await shrink(await withoutHeic(picked));
  return new File([photo], picked.name, { type: photo.type });
}

/** 붙일 준비가 된 사진: 줄인 파일과, 보내는 동안 말풍선에 보일 이 창 안의 주소. */
export type ReadyPhoto = ChatPhoto & { readonly file: Blob };

/** 고른 파일을 줄여서 붙일 수 있게 한다. 그림으로 열리지 않으면 던진다. */
async function readyPhoto(id: string, picked: File): Promise<ReadyPhoto> {
  const file = await shrink(await withoutHeic(picked));
  const { width, height } = await createImageBitmap(file);
  const src = URL.createObjectURL(file);
  return { id, file, src, large: src, width, height };
}

/** 이미 올라간 파일. 글을 다시 보낼 때 다시 올리지 않는다. */
const uploaded = new WeakMap<Blob, string>();

/** 사진들을 차례대로 `upload` 하고 그 번호들을 준다. */
export async function uploadOnce(
  photos: readonly ReadyPhoto[],
  upload: (file: Blob) => Promise<string>,
): Promise<string[]> {
  const ids: string[] = [];
  for (const { file } of photos) {
    const id = uploaded.get(file) ?? (await upload(file));
    uploaded.set(file, id);
    ids.push(id);
  }
  return ids;
}

/** 올린 지 오래돼 서비스가 지운 사진은 다음에 새로 올린다. */
export function forgetUploads(photos: readonly ReadyPhoto[]): void {
  for (const { file } of photos) uploaded.delete(file);
}

type Picked = { readonly id: string; readonly ready?: ReadyPhoto };

/** 글에 붙이려고 고른 사진들. 줄이는 동안에도 자리가 보이고, 열리지 않는 것은 빠진다. `send` 는 다 줄인 뒤에 `onSend` 를 부른다. */
export function usePicked({
  most,
  onSend,
  onNotPhoto,
  onTooMany,
}: {
  most: number;
  onSend: (photos: ReadyPhoto[]) => void;
  /** 사진으로 열리지 않아 뺀 파일의 이름. */
  onNotPhoto: (name: string) => void;
  /** `most` 장이 넘는 것은 뺐다. */
  onTooMany: () => void;
}) {
  const [picked, setPicked] = useState<readonly Picked[]>([]);
  const [going, setGoing] = useState(false);
  const all = picked.flatMap(({ ready }) => ready ?? []);
  const waits = all.length < picked.length;
  const go = useEffectEvent(() => {
    setGoing(false);
    setPicked([]);
    onSend(all);
  });
  useEffect(() => {
    if (going && !waits) go();
  }, [going, waits]);
  const add = async (id: string, file: File) => {
    try {
      const ready = await readyPhoto(id, file);
      setPicked((now) => now.map((each) => (each.id === id ? { id, ready } : each)));
    } catch {
      onNotPhoto(file.name);
      setPicked((now) => now.filter((each) => each.id !== id));
    }
  };
  return {
    picked: picked.map(({ id, ready }) => ({ id, src: ready?.src })),
    send: () => setGoing(true),
    onPick: (files: File[]) => {
      const room = files.slice(0, most - picked.length);
      if (room.length < files.length) onTooMany();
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
