"use client";

import { dropInterest, type Interest, takeInterest } from "@perfectory/platform/member";
import { interestsOptions } from "@perfectory/platform/member/query";
import { type Read, useRead } from "@perfectory/ui/read";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useSignedIn } from "@/lib/session/signed-in";

type Target = Pick<Interest, "target_kind" | "target_id">;

/** 하트 하나. 누르면 답을 기다리지 않고 바뀌고, 거절되면 돌아와요. `on` 은 로그인하지 않았으면 `undefined` 예요. */
export function useInterest({ target_kind, target_id }: Target) {
  const queryClient = useQueryClient();
  const options = interestsOptions({ query: { target_kind } });
  const { queryKey } = options;
  const kept = useRead(useSignedIn() ? options : null);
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
  return { on: kept.map((all) => all?.some((each) => each.target_id === target_id)), toggle };
}

export interface Kept {
  /** 지금 담겨 있는 것. */
  readonly now: readonly string[];
  /** 여기서 뺀 것도 이 화면을 떠날 때까지 제자리에 남아요: 잘못 뺐으면 같은 자리에서 다시 담아요. */
  readonly ids: readonly string[];
}

/** 담아 둔 것들, 최근에 담은 것부터. */
export function useKept(target_kind: Target["target_kind"]): Read<Kept> {
  const [held, setHeld] = useState<readonly string[]>([]);
  const kept = useRead(interestsOptions({ query: { target_kind } })).map((all) => {
    const now = all.map(({ target_id }) => target_id);
    const fresh = now.filter((id) => !held.includes(id));
    return { now, ids: fresh.length > 0 ? [...fresh, ...held] : held };
  });
  const same = () => held;
  const ids = kept.match({ waiting: same, lost: same, read: (all) => all.ids });
  if (ids !== held) setHeld(ids);
  return kept;
}
