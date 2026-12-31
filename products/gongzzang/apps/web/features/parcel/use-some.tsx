/** @jsxImportSource @perfectory/ui */
"use client";

import { Button } from "@perfectory/ui";
import { type ReactNode, useState } from "react";
import findSaleWords from "@/lib/i18n/messages/find-sale.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";

const useTranslations = translationsFrom(findSaleWords);

const STEP = 20;

/** 긴 목록의 앞 스무 줄과, 스무 줄씩 더 보는 단추. 한 필지에 회차가 수백 개일 수 있어요. */
export function useSome<Row>(all: readonly Row[]): { some: Row[]; more: ReactNode } {
  const t = useTranslations("find.sale");
  const [many, setMany] = useState(STEP);
  const left = all.length - many;
  return {
    some: all.slice(0, many),
    more: left > 0 && (
      <Button block color="neutral" variant="weak" onPress={() => setMany(many + STEP)}>
        {t("more", { count: left })}
      </Button>
    ),
  };
}
