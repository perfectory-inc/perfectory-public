/** @jsxImportSource @perfectory/ui */
"use client";

import { createContext, type ReactNode, useContext } from "react";
import type { Membership } from "@/lib/data/membership";

const Member = createContext<Membership | null>(null);

/** 틀이 읽은 회원의 지금을 그 안의 화면에 줘요. 로그인하지 않았거나 서비스가 답하지 않았으면 null. */
export function MemberProvider({
  membership,
  children,
}: {
  readonly membership: Membership | null;
  readonly children: ReactNode;
}): React.ReactElement {
  return <Member value={membership}>{children}</Member>;
}

export const useMembership = (): Membership | null => useContext(Member);
