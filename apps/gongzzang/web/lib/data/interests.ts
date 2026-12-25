"use client";

import { dropInterest, type Interest, takeInterest } from "@perfectory/platform/member";
import { interestsOptions } from "@perfectory/platform/member/query";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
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
    readAgain: kept.isLoadingError ? kept.refetch : undefined,
    toggle,
  };
}
