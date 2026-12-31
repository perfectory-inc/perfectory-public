"use client";

import type { Colleague, Membership } from "@perfectory/platform/member";
import { type Read, useReads } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { colleaguesQuery } from "@/lib/data/business";
import { wordOf } from "@/lib/i18n/word-of";

/** 내가 대표인 소속들. 매물을 맡은 사람은 대표만 바꿔요. */
export const representedIn = (memberships: readonly Membership[]): readonly Membership[] =>
  memberships.filter(({ role }) => role === "representative");

export type InCharge = Colleague & {
  /** 부르는 이름: 본인인증한 이름. */
  readonly called: string;
  /** 직위. */
  readonly does: string;
  /** 나예요. */
  readonly me: boolean;
};

/** 소속마다, 거기서 함께하는 사람들. */
export function usePeople(of: readonly Membership[]): readonly Read<readonly InCharge[]>[] {
  const roleOf = useTranslations("business.role");
  const unknown = useTranslations("business.people")("unknown");
  const reads = useReads(
    of.map(({ organization }) => colleaguesQuery(organization.organization_id)),
  );
  return reads.map((read, at) =>
    read.map((people) =>
      people.map((person) => ({
        ...person,
        called: person.name ?? unknown,
        me: person.member_id === of[at]?.member_id,
        does: wordOf(roleOf, `${of[at]?.organization.kind}.${person.role}`) ?? "",
      })),
    ),
  );
}
