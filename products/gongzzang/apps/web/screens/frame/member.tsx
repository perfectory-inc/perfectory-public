/** @jsxImportSource @perfectory/ui */
"use client";

import type { Membership as Belonging } from "@perfectory/platform/member";
import { myMembershipsQueryKey } from "@perfectory/platform/member/query";
import { GivenReads } from "@perfectory/ui/read";
import { dehydrate, QueryClient } from "@tanstack/react-query";
import { createContext, type ReactNode, useContext, useMemo } from "react";
import type { Membership } from "@/lib/data/membership";

const Member = createContext<Membership | null>(null);

/** 서버가 화면과 함께 읽은 내 소속과, 읽은 때(ms). */
export interface ReadBelongings {
  readonly data: Belonging[];
  readonly updatedAt: number;
}

/**
 * 틀이 읽은 회원의 지금을 그 안의 화면에 줘요. 로그인하지 않았거나 서비스가 답하지 않았으면 null. 소속은 메뉴를 가르는
 * 것이라 화면과 함께 와요: 나중에 오면 메뉴가 바뀌어요.
 */
export function MemberProvider({
  membership,
  belongings,
  children,
}: {
  readonly membership: Membership | null;
  readonly belongings: ReadBelongings | null;
  readonly children: ReactNode;
}): React.ReactElement {
  const given = useMemo(() => {
    if (!belongings) return null;
    const { data, updatedAt } = belongings;
    const client = new QueryClient();
    client.setQueryData(myMembershipsQueryKey(), data, { updatedAt });
    return dehydrate(client);
  }, [belongings]);
  return (
    <Member value={membership}>
      <GivenReads state={given}>{children}</GivenReads>
    </Member>
  );
}

export const useMembership = (): Membership | null => useContext(Member);
