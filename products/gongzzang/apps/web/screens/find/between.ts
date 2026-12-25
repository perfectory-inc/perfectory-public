"use client";

import { useTranslations } from "next-intl";
import type { RangeValue } from "@/lib/listings/filters";

/** 범위의 짧은 말: 「10억부터」, 「30억까지」, 「10억~30억」. 정하지 않았으면 비어요. */
export function useBetween(): (range: RangeValue, say: (value: number) => string) => string {
  const t = useTranslations("find.filter");
  return ([low, high], say) => {
    if (low === undefined) return high === undefined ? "" : t("to", { most: say(high) });
    if (high === undefined) return t("from", { least: say(low) });
    return t("between", { least: say(low), most: say(high) });
  };
}
