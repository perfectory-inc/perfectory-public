"use client";

import { Read, useExtra, useExtras } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { isNotMember } from "@/lib/api/refusal";

type Name = Parameters<ReturnType<typeof useTranslations<"frame.lost">>>[0];

/** 가입 전이라 거절된 것은 못 읽은 것이 아니라 그 사람에게 없는 것이에요. */
const had = <T>(read: Read<T>): Read<T | undefined> =>
  read.match<Read<T | undefined>>({
    waiting: () => read,
    lost: ({ error }) => (isNotMember(error) ? Read.of(undefined) : read),
    read: () => read,
  });

/** 판의 곁에 놓는 작은 것. 못 읽으면 판이 머리 아래에 그 이름을 말해요. */
export const useAside = <T>(read: Read<T>, name: Name): T | undefined =>
  useExtra(had(read), useTranslations("frame.lost")(name));

/** 그런 것 여럿. 못 읽은 것만 비어요. */
export const useAsides = <T>(reads: readonly Read<T>[], name: Name): (T | undefined)[] =>
  useExtras(reads.map(had), useTranslations("frame.lost")(name));
