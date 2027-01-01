"use client";

import type { Colleague, Membership } from "@perfectory/platform/member";
import { type Read, useReads } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { colleaguesQuery } from "@/lib/data/business";
import { wordOf } from "@/lib/i18n/word-of";

/** 내 소속 가운데 내가 이 일을 할 수 있는 곳들. 누가 무엇을 하는지는 회원 서비스가 정해요. */
export const whereMay = (
  memberships: readonly Membership[],
  duty: Membership["can"][number],
): readonly Membership[] => memberships.filter(({ can }) => can.includes(duty));

/** 이 매물을 내놓은 사무소에서 공동중개를 정할 수 있는지. */
export const mayShare = (memberships: readonly Membership[], office: string | null): boolean =>
  whereMay(memberships, "offer").some(
    ({ organization }) => organization.organization_id === office,
  );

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
