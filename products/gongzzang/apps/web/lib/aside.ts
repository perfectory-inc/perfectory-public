"use client";

import { type Read, useExtra, useExtras } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";

type Name = Parameters<ReturnType<typeof useTranslations<"frame.lost">>>[0];

/** 판의 곁에 놓는 작은 것. 못 읽으면 판이 머리 아래에 그 이름을 말해요. */
export const useAside = <T>(read: Read<T>, name: Name): T | undefined =>
  useExtra(read, useTranslations("frame.lost")(name));

/** 그런 것 여럿. 못 읽은 것만 비어요. */
export const useAsides = <T>(reads: readonly Read<T>[], name: Name): (T | undefined)[] =>
  useExtras(reads, useTranslations("frame.lost")(name));
