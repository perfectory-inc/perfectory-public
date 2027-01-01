"use client";

import { changeSavedReplies } from "@perfectory/platform/member";
import { mySavedRepliesOptions } from "@perfectory/platform/member/query";
import { useRead } from "@perfectory/ui/read";
import { useQueryClient } from "@tanstack/react-query";
import { useSend } from "@/lib/send";

/** 같은 말은 한 번만. */
const once = (texts: readonly string[] = []) => [...new Set(texts)];

/** 내가 자주 쓰는 말들. 고치거나 지우면 목록을 통째로 다시 적어요. `failed` 는 못 적었다는 말이에요. */
export function useSavedReplies(failed: string) {
  const client = useQueryClient();
  const options = mySavedRepliesOptions();
  const texts = useRead(options).map((had) => once(had.texts));
  const save = useSend({
    send: async (texts: readonly string[]) =>
      (await changeSavedReplies({ body: { texts: once(texts) } })).data,
    shows: "after",
    done: (now) => client.setQueryData(options.queryKey, now),
    tells: "here",
    failed,
  });
  return { texts, save };
}
