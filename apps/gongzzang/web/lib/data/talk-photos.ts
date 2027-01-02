"use client";

import { RELAY_BASE } from "@perfectory/platform";
import { type ConversationPhoto, uploadConversationPhoto } from "@perfectory/platform/member";
import type { ChatPhoto } from "@perfectory/ui";

/** 사진 하나를 올리고 번호를 줘요. */
export async function uploadPhoto(conversation_id: string, body: Blob): Promise<string> {
  const headers = { "Content-Type": body.type };
  const path = { conversation_id };
  return (await uploadConversationPhoto({ path, body, headers })).data.photo_id;
}

/** 받은 사진의 주소. 대화에 든 사람에게만 열려요. */
export function photoOf(conversation_id: string, photo: ConversationPhoto): ChatPhoto {
  const { photo_id: id, width, height } = photo;
  const at = `${RELAY_BASE}/v1/me/conversations/${conversation_id}/photos/${id}?size=`;
  return { id, src: `${at}small`, large: `${at}large`, width, height };
}
