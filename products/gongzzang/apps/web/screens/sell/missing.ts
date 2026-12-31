"use client";

import type { Violation } from "@perfectory/platform/listing";
import sellSavedWords from "@/lib/i18n/messages/sell-saved.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import type { MyListing } from "@/lib/listings/mutations";

const useTranslations = translationsFrom(sellSavedWords);

/** 중개 매물이 꼭 말할 것이 빠진 사무소의 매물인가. 채우기 전에는 아직 내놓고 있다는 답을 받지 않아요. */
export const lacksAdvertised = ({ listing, state }: Pick<MyListing, "listing" | "state">) =>
  listing.transaction_method === "brokerage" && state.missing.length > 0;

/** 빠졌다는 칸의 이름: `spaces[0].facilities.directions` 는 `directions`. */
const lastOf = ({ field }: Violation) => field.split(".").at(-1) ?? "";

/** 빠진 것이 중개 매물이 꼭 말할 것인가. 다른 것이 맞지 않는 옛 매물은 그 물음으로 풀리지 않아요. */
export const isOfAdvertised = (of: Violation) =>
  ["move_in_type", "spaces", "directions", "toilet_count"].includes(lastOf(of));

/** 빠진 것들의 이름: 「입주할 수 있는 날, 화장실 수」. 이름을 모르면 서비스의 말이에요. */
export function useMissing(): (of: readonly Violation[]) => string {
  const t = useTranslations("sell.missing");
  return (of) => [...new Set(of.map((each) => wordOf(t, lastOf(each)) ?? each.detail))].join(", ");
}
