"use client";

import type { Colleague, Organization } from "@perfectory/platform/member";
import { colleaguesOptions } from "@perfectory/platform/member/query";
import { useQueries } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useBusiness } from "../me/use-business";

/** 내가 대표인 사무소와 사업자. 매물을 맡은 사람은 대표만 바꿔요. */
export const useRepresented = (): readonly Organization[] =>
  useBusiness()
    .memberships.filter(({ role }) => role === "representative")
    .map(({ organization }) => organization);

export type InCharge = Colleague & {
  /** 부르는 이름: 본인인증한 이름. */
  readonly called: string;
  /** 직위. */
  readonly does: string;
  /** 나예요. */
  readonly me: boolean;
};

/** `of` 에서 함께하는 사람들, 회원 번호로. 아직 읽는 중이거나 못 읽었으면 비어 있어요. */
export function usePeople(of: readonly Organization[]): ReadonlyMap<string, InCharge> {
  const roleOf = useTranslations("business.role");
  const { memberships } = useBusiness();
  const unknown = useTranslations("business.people")("unknown");
  const read = useQueries({
    queries: of.map(({ organization_id }) => colleaguesOptions({ path: { organization_id } })),
  });
  return new Map(
    of.flatMap(({ kind }, at) =>
      (read[at]?.data ?? []).map((person) => {
        const does = `${kind}.${person.role}`;
        return [
          person.member_id,
          {
            ...person,
            called: person.name ?? unknown,
            me: memberships.some(({ member_id }) => member_id === person.member_id),
            does: roleOf.has(does) ? roleOf(does) : "",
          },
        ] as const;
      }),
    ),
  );
}
