"use client";

import { RELAY_BASE } from "@perfectory/platform";
import { type ConversationPhoto, uploadConversationPhoto } from "@perfectory/platform/member";
import type { ChatPhoto } from "@perfectory/ui";
import { forgetUploads, type ReadyPhoto, uploadOnce } from "@perfectory/ui/photo";
import { refusalOf } from "@/lib/api/refusal";

/** 한 글에 붙일 수 있는 사진의 수. 회원 서비스의 한도예요. */
export const PHOTOS_MAX = 30;

/** 사진들을 차례대로 올리고 번호를 줘요. */
export const uploadPhotos = (
  conversation_id: string,
  photos: readonly ReadyPhoto[],
): Promise<string[]> =>
  uploadOnce(photos, async (body) => {
    const headers = { "Content-Type": body.type };
    const path = { conversation_id };
    return (await uploadConversationPhoto({ path, body, headers })).data.photo_id;
  });

/** 올린 지 오래돼 서비스가 지운 사진은 다음에 새로 올려요. */
export function forgetStale(error: unknown, photos: readonly ReadyPhoto[]): void {
  if (refusalOf(error).code === "photo_not_ready") forgetUploads(photos);
}

/** 받은 사진의 주소. 대화에 든 사람에게만 열려요. */
export function photoOf(conversation_id: string, photo: ConversationPhoto): ChatPhoto {
  const { photo_id: id, width, height } = photo;
  const at = `${RELAY_BASE}/v1/me/conversations/${conversation_id}/photos/${id}?size=`;
  return { id, src: `${at}small`, large: `${at}large`, width, height };
}
