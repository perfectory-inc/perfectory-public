"use client";

import type { Colleague, Organization } from "@perfectory/platform/member";
import { useQueries } from "@tanstack/react-query";
import { colleaguesQuery } from "@/lib/data/business";
import businessRoleWords from "@/lib/i18n/messages/business-role.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { useBusiness } from "../me/use-business";

const useTranslations = translationsFrom(businessRoleWords);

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
    queries: of.map(({ organization_id }) => colleaguesQuery(organization_id)),
  });
  return new Map(
    of.flatMap(({ kind }, at) =>
      (read[at]?.data ?? []).map((person) => {
        return [
          person.member_id,
          {
            ...person,
            called: person.name ?? unknown,
            me: memberships.some(({ member_id }) => member_id === person.member_id),
            does: wordOf(roleOf, `${kind}.${person.role}`) ?? "",
          },
        ] as const;
      }),
    ),
  );
}
