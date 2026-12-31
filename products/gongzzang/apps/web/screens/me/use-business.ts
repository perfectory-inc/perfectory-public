"use client";

import type { Claim, Membership } from "@perfectory/platform/member";
import { myClaimsOptions, myMembershipsOptions } from "@perfectory/platform/member/query";
import { Read, useRead } from "@perfectory/ui/read";
import { claimsToShow } from "@/lib/data/business";

/** 확인 중인 사업자 인증이 있는 동안 다시 읽는 간격. 주소 확인은 몇 분 걸려요. */
const CHECKING_REFETCH_MS = 5_000;
/** 국세청이 답하지 않아 받아 둔 인증만 있을 때. 언제 답할지 몰라요. */
const SILENT_REFETCH_MS = 30_000;

/** 확인 중인 이 인증들을 다시 읽는 간격. */
function refetchOf(checking: readonly Claim[] = []): number | false {
  if (checking.length === 0) return false;
  // 회원 서비스가 아직 옛 판이면 `tax_office_silent` 가 없어요.
  return checking.every((claim) => claim.tax_office_silent)
    ? SILENT_REFETCH_MS
    : CHECKING_REFETCH_MS;
}

export interface Business {
  readonly memberships: readonly Membership[];
  /** 끝난 것까지 모두. 보고 있던 인증이 끝났는지 여기서 알아요. */
  readonly every: readonly Claim[];
  /** 아직 끝나지 않았거나 받지 않은 것. */
  readonly claims: readonly Claim[];
}

const none = () => undefined;

/** 내 소속과 하던 인증. 인증이 진행되는 동안 저절로 다시 읽어요. */
export function useBusiness(): Read<Business> {
  const every = useRead({
    ...myClaimsOptions(),
    refetchInterval: ({ state }) =>
      // 명부에 오르기를 기다리는 사무소는 며칠이 걸릴 수 있고, 되면 알림으로 말해요.
      refetchOf(
        state.data?.filter((claim) => claim.state === "checking" && claim.kind === "business"),
      ),
  });
  const checking = every.match({
    waiting: none,
    lost: none,
    read: (claims) => claims.filter(({ state }) => state === "checking"),
  });
  const memberships = useRead({ ...myMembershipsOptions(), refetchInterval: refetchOf(checking) });
  return Read.all({ every, memberships }).map((mine) => ({
    ...mine,
    claims: claimsToShow(mine.every, mine.memberships).filter(({ state }) => state !== "joined"),
  }));
}

/** 내 소속. */
export const useMemberships = (): Read<readonly Membership[]> => useRead(myMembershipsOptions());

/** 내가 함께하는 중개사무소의 소속. 사무소 사람에게는 손님의 메뉴 대신 사무소의 메뉴가 있어요. `asked` 가 아니면 묻지 않고 없는 것이에요. */
export const useOffice = (asked = true): Read<Membership | undefined> =>
  useRead(asked ? myMembershipsOptions() : null).map((memberships) =>
    memberships?.find(({ organization }) => organization.kind === "brokerage"),
  );
