"use client";

import {
  agreeVisit,
  type Conversation,
  cancelVisit,
  type NewVisit,
  proposeVisit,
} from "@perfectory/platform/member";
import { saidKey, talkKey } from "@perfectory/ui/talk";
import { useQueryClient } from "@tanstack/react-query";
import { type Telling, useSend } from "@/lib/send";
import { TALKS_KEY } from "./talks-key";

/** 약속에 하는 일: 만나자고 하기, 좋다고 하기, 취소하거나 거절하기. */
type Visiting =
  | ({ readonly to: "propose" } & NewVisit)
  | { readonly to: "agree" | "cancel"; readonly number: number };

/** 방문 약속을 잡고, 답하고, 취소해요. */
export function useVisiting(conversation_id: string, telling: Telling) {
  const client = useQueryClient();
  return useSend({
    send: async (visiting: Visiting, key): Promise<Conversation | undefined> => {
      if (visiting.to === "propose") {
        const { place, starts_at } = visiting;
        const headers = { "Idempotency-Key": key };
        await proposeVisit({ path: { conversation_id }, body: { place, starts_at }, headers });
        return undefined;
      }
      const path = { conversation_id, number: visiting.number };
      return (await (visiting.to === "agree" ? agreeVisit : cancelVisit)({ path })).data;
    },
    shows: "after",
    done: (talk) => talk && client.setQueryData(talkKey(conversation_id), talk),
    // 거절되었으면 그 사이에 상대가 바꾼 것이라, 지금 것을 다시 읽어요.
    reread: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: TALKS_KEY }),
        client.invalidateQueries({ queryKey: talkKey(conversation_id), exact: true }),
        client.invalidateQueries({ queryKey: saidKey(conversation_id) }),
      ]),
    ...telling,
  });
}
