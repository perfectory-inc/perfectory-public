"use client";

import type { Organization } from "@perfectory/platform/member";
import { myClaimsOptions, myMembershipsOptions } from "@perfectory/platform/member/query";
import { useQuery } from "@tanstack/react-query";
import { claimsToShow } from "@/lib/data/business";

/** 확인 중인 사업자 인증이 있는 동안 다시 읽는 간격. 주소 확인은 몇 분 걸려요. */
const CHECKING_REFETCH_MS = 5_000;

/** 내 소속과, 아직 끝나지 않았거나 받지 않은 인증. 인증이 진행되는 동안 저절로 다시 읽어요. */
export function useBusiness() {
  const claims = useQuery({
    ...myClaimsOptions(),
    refetchInterval: ({ state }) =>
      // 명부에 오르기를 기다리는 사무소는 며칠이 걸릴 수 있고, 되면 알림으로 말해요.
      state.data?.some((claim) => claim.state === "checking" && claim.kind === "business")
        ? CHECKING_REFETCH_MS
        : false,
  });
  const checking = claims.data?.some(({ state }) => state === "checking") ?? false;
  const memberships = useQuery({
    ...myMembershipsOptions(),
    refetchInterval: checking ? CHECKING_REFETCH_MS : false,
  });
  return {
    loading: claims.isPending || memberships.isPending,
    failed: claims.isLoadingError || memberships.isLoadingError,
    again: () => void Promise.all([claims.refetch(), memberships.refetch()]),
    memberships: memberships.data ?? [],
    /** 끝난 것까지 모두. 보고 있던 인증이 끝났는지 여기서 알아요. */
    every: claims.data ?? [],
    claims: claimsToShow(claims.data ?? [], memberships.data ?? []).filter(
      ({ state }) => state !== "joined",
    ),
  };
}

/** 내가 함께하는 중개사무소. 사무소 사람에게는 손님의 메뉴 대신 사무소의 메뉴가 있어요. */
export const useOffice = (enabled = true): Organization | undefined =>
  useQuery({ ...myMembershipsOptions(), enabled }).data?.find(
    ({ organization }) => organization.kind === "brokerage",
  )?.organization;
