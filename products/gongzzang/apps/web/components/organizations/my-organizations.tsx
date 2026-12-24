"use client";

import { Button, QueryState } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useRef, useState } from "react";

import { ClaimChoice } from "@/components/organizations/claim-choice";
import { MyClaims } from "@/components/organizations/my-claims";
import { MyMemberships } from "@/components/organizations/my-memberships";
import {
  claimsToShow,
  fetchMyStanding,
  type OrganizationKind,
  STANDING_QUERY_KEY,
} from "@/lib/members/organizations";

/** 확인 중인 신청이 있는 동안 다시 읽는 간격. 주소 확인은 몇 분 걸려요. */
const CHECKING_REFETCH_MS = 5_000;

/** 내 신청과 소속, 그리고 새로 신청하는 자리. */
export function MyOrganizations(): React.ReactElement {
  const t = useTranslations("organization");
  const [chosen, setChosen] = useState<OrganizationKind | null>(null);
  const start = useRef<HTMLDivElement>(null);
  const standing = useQuery({
    queryKey: STANDING_QUERY_KEY,
    queryFn: fetchMyStanding,
    refetchInterval: (query) =>
      query.state.data?.claims.some(
        // 명부에 오르기를 기다리는 사무소는 하루 이틀 걸리고, 되면 알림으로 말해요.
        (claim) => claim.state === "checking" && claim.kind === "business",
      )
        ? CHECKING_REFETCH_MS
        : false,
  });

  return (
    <QueryState read={standing} failed={t("page.loadError")} empty={null}>
      {({ memberships, claims }) => {
        // 하던 신청이 있거나 다시 할 단추가 신청에 있으면 처음 물음은 묻지 않아요.
        const settled = claims.every(({ state }, at) =>
          at === 0 ? state === "joined" : state !== "checking" && state !== "waiting",
        );
        const asked = settled && memberships.length === 0;
        const another =
          settled && memberships.some(({ organization }) => organization.kind === "business");
        return (
          <>
            <MyClaims
              claims={claimsToShow(claims, memberships)}
              onClaimAgain={(kind) => {
                setChosen(kind);
                start.current?.scrollIntoView();
              }}
            />
            <MyMemberships memberships={memberships} />
            <div ref={start}>
              {(asked || chosen !== null) && (
                <ClaimChoice ask={memberships.length === 0} chosen={chosen} onChoose={setChosen} />
              )}
              {another && chosen === null && (
                <Button
                  type="button"
                  variant="link"
                  className="px-0"
                  onClick={() => setChosen("business")}
                >
                  {t("choose.another")}
                </Button>
              )}
            </div>
          </>
        );
      }}
    </QueryState>
  );
}
