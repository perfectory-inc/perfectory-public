"use client";

import { changeSavedReplies } from "@perfectory/platform/member";
import { mySavedRepliesOptions } from "@perfectory/platform/member/query";
import { useRead } from "@perfectory/ui/read";
import { useMutation, useQueryClient } from "@tanstack/react-query";

/** 같은 말은 한 번만. */
const once = (texts: readonly string[] = []) => [...new Set(texts)];

/** 내가 자주 쓰는 말들. 고치거나 지우면 목록을 통째로 다시 적어요. */
export function useSavedReplies() {
  const client = useQueryClient();
  const options = mySavedRepliesOptions();
  const texts = useRead(options).map((had) => once(had.texts));
  const save = useMutation({
    mutationFn: async (texts: readonly string[]) =>
      (await changeSavedReplies({ body: { texts: once(texts) } })).data,
    onSuccess: (now) => client.setQueryData(options.queryKey, now),
  });
  return { texts, save };
}
