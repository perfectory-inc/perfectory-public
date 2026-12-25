"use client";

import { dropInterest, type Interest, takeInterest } from "@perfectory/platform/member";
import { interestsOptions } from "@perfectory/platform/member/query";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useSignedIn } from "@/lib/session/signed-in";

type Target = Pick<Interest, "target_kind" | "target_id">;

/**
 * 하트 하나. 누르면 답을 기다리지 않고 바뀌고, 거절되면 돌아와요. `on` 은 모르면 `undefined` 예요: 읽지 못했을 때 빈
 * 하트를 보이면 담지 않았다고 말하는 셈이에요.
 */
export function useInterest({ target_kind, target_id }: Target) {
  const queryClient = useQueryClient();
  const options = interestsOptions({ query: { target_kind } });
  const { queryKey } = options;
  const kept = useQuery({ ...options, enabled: useSignedIn() });
  const toggle = useMutation({
    mutationFn: async (keep: boolean) => {
      await (keep ? takeInterest : dropInterest)({ path: { target_kind, target_id } });
    },
    onMutate: async (keep) => {
      await queryClient.cancelQueries({ queryKey });
      const before = queryClient.getQueryData(queryKey);
      queryClient.setQueryData(queryKey, (now) => {
        const others = now?.filter((each) => each.target_id !== target_id) ?? [];
        const since = new Date().toISOString();
        return keep ? [{ target_kind, target_id, since }, ...others] : others;
      });
      return before;
    },
    onError: (_error, _keep, before) => queryClient.setQueryData(queryKey, before),
    onSettled: () => queryClient.invalidateQueries({ queryKey }),
  });
  return {
    on: kept.data?.some((each) => each.target_id === target_id),
    error: kept.error,
    readAgain: kept.isLoadingError ? kept.refetch : undefined,
    toggle,
  };
}

/**
 * 담아 둔 것들, 최근에 담은 것부터. 여기서 뺀 것도 이 화면을 떠날 때까지 `ids` 의 제자리에 남아요: 잘못 뺐으면 같은
 * 자리에서 다시 담아요.
 */
export function useKept(target_kind: Target["target_kind"]) {
  const read = useQuery({
    ...interestsOptions({ query: { target_kind } }),
    enabled: useSignedIn(),
  });
  const [held, setHeld] = useState<readonly string[]>([]);
  const now = read.data?.map(({ target_id }) => target_id) ?? [];
  const fresh = now.filter((id) => !held.includes(id));
  const ids = fresh.length > 0 ? [...fresh, ...held] : held;
  if (ids !== held) setHeld(ids);
  return { read, ids, now };
}
