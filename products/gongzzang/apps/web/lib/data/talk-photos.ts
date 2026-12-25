"use client";

import { RELAY_BASE } from "@perfectory/platform";
import { type ConversationPhoto, uploadConversationPhoto } from "@perfectory/platform/member";
import type { ChatPhoto } from "@perfectory/ui";
import { refusalOf } from "@/lib/api/refusal";
import { withoutHeic } from "@/lib/media/heic";
import { shrink } from "./business";

/** 한 글에 붙일 수 있는 사진의 수. 회원 서비스의 한도예요. */
export const PHOTOS_MAX = 30;

/** 붙일 준비가 된 사진: 줄인 파일과, 보내는 동안 말풍선에 보일 이 창 안의 주소. */
export type ReadyPhoto = ChatPhoto & { readonly file: Blob };

/** 고른 파일을 줄여서 붙일 수 있게 해요. 그림으로 열리지 않으면 던져요. */
export async function readyPhoto(picked: File): Promise<Omit<ReadyPhoto, "id">> {
  const file = await shrink(await withoutHeic(picked));
  const { width, height } = await createImageBitmap(file);
  const src = URL.createObjectURL(file);
  return { file, src, large: src, width, height };
}

/** 대화에 이미 올라간 파일. 글을 다시 보낼 때 다시 올리지 않아요. */
const uploaded = new WeakMap<Blob, string>();

/** 사진들을 차례대로 올리고 번호를 줘요. */
export async function uploadPhotos(
  conversation_id: string,
  photos: readonly ReadyPhoto[],
): Promise<string[]> {
  const ids: string[] = [];
  for (const { file } of photos) {
    let id = uploaded.get(file);
    if (!id) {
      const headers = { "Content-Type": file.type };
      const { data } = await uploadConversationPhoto({
        path: { conversation_id },
        body: file,
        headers,
      });
      id = data.photo_id;
      uploaded.set(file, id);
    }
    ids.push(id);
  }
  return ids;
}

/** 올린 지 오래돼 서비스가 지운 사진은 다음에 새로 올려요. */
export function forgetStale(error: unknown, photos: readonly ReadyPhoto[]): void {
  if (refusalOf(error).code === "photo_not_ready") {
    for (const { file } of photos) uploaded.delete(file);
  }
}

/** 받은 사진의 주소. 대화에 든 사람에게만 열려요. */
export function photoOf(conversation_id: string, photo: ConversationPhoto): ChatPhoto {
  const { photo_id: id, width, height } = photo;
  const at = `${RELAY_BASE}/v1/me/conversations/${conversation_id}/photos/${id}?size=`;
  return { id, src: `${at}small`, large: `${at}large`, width, height };
}
