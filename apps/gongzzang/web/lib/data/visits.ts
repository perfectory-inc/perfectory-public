"use client";

import {
  agreeVisit,
  type Conversation,
  cancelVisit,
  type NewVisit,
  proposeVisit,
} from "@perfectory/platform/member";
import { saidKey, talkKey } from "@perfectory/ui/talk";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { TALKS_KEY } from "./talks-key";

/** 약속에 하는 일: 만나자고 하기, 좋다고 하기, 취소하거나 거절하기. */
type Visiting =
  /** `key` 가 같으면 다시 보내도 약속은 하나예요. */
  | ({ readonly to: "propose"; readonly key: string } & NewVisit)
  | { readonly to: "agree" | "cancel"; readonly number: number };

/** 방문 약속을 잡고, 답하고, 취소해요. */
export function useVisiting(conversation_id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (visiting: Visiting): Promise<Conversation | undefined> => {
      if (visiting.to === "propose") {
        const { key, place, starts_at } = visiting;
        const headers = { "Idempotency-Key": key };
        await proposeVisit({ path: { conversation_id }, body: { place, starts_at }, headers });
        return undefined;
      }
      const path = { conversation_id, number: visiting.number };
      return (await (visiting.to === "agree" ? agreeVisit : cancelVisit)({ path })).data;
    },
    onSuccess: (talk) => talk && client.setQueryData(talkKey(conversation_id), talk),
    // 거절되었으면 그 사이에 상대가 바꾼 것이라, 지금 것을 다시 읽어요.
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: TALKS_KEY }),
        client.invalidateQueries({ queryKey: talkKey(conversation_id), exact: true }),
        client.invalidateQueries({ queryKey: saidKey(conversation_id) }),
      ]),
  });
}
