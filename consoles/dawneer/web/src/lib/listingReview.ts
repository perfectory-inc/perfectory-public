// What the listing review screens say about a listing.
import { formatAreaM2, formatPnu, formatPriceKrw } from "@perfectory/korean";
import type { BadgeColor } from "@perfectory/ui";

import type { LeftOut, Listing, ListingHead, ListingState, ListingView, ToMend } from "@perfectory/platform/listing";
import { noRight, refusal } from "./refusal";

const CLOSED: Record<NonNullable<ListingState["closed_reason"]>, string> = {
  sold: "거래됨",
  withdrawn: "내림",
  reported: "신고로 내림",
  member_left: "올린 회원이 탈퇴해 내림",
  organization_closed: "영업이 끝나 내림",
  discarded: "올리지 않고 버림",
};
const HIDDEN: Record<NonNullable<ListingState["hidden"]>, string> = {
  organization_paused: "쉬는 중이라 안 보임",
  organization_closed: "폐업이라 안 보임",
  nobody_acting: "맡은 회원이 없어 안 보임",
  contract_over: "중개 계약이 끝나 안 보임",
  unanswered: "내놓고 있는지 답이 없어 안 보임",
};
const REVISION: Record<Exclude<ListingState["revision"], "none">, [BadgeColor, string]> = {
  draft: ["grey", "쓰는 중"],
  in_review: ["yellow", "검토 대기"],
  rejected: ["red", "돌려보냄"],
};

/** Where a listing stands: what the public is shown of it, and beside it what is being changed. */
export function listingStatus(state: ListingState): [BadgeColor, string][] {
  const out: [BadgeColor, string][] =
    state.publication === "published"
      ? [state.hidden ? ["yellow", HIDDEN[state.hidden]] : ["green", "공개 중"]]
      : state.closed_reason
        ? [["grey", CLOSED[state.closed_reason]]]
        : [];
  return state.revision === "none" ? out : [...out, REVISION[state.revision]];
}

/** Who sees a published listing, as its lister chose: the words of the lister's own form, and what publishing does. */
export const VISIBILITY: Record<Listing["visibility"], [label: string, published: string]> = {
  public: ["전체 공개", "누구나 바로 볼 수 있습니다."],
  verified_business: ["인증 사업자만", "인증한 사업자만 볼 수 있습니다. 매물을 올린 회원이 그렇게 골랐습니다."],
  private: ["비공개", "올린 쪽과, 의뢰를 받고 이 매물을 보내 준 회원만 봅니다. 매물을 올린 회원이 비공개로 골랐습니다."],
};

const MEND_LABEL: Record<ToMend, string> = {
  address: "주소",
  offered: "파는 것",
  price: "가격",
  photos: "사진",
  description: "설명",
  papers: "서류",
};
/** What staff may point at when they send a listing back, and its word. */
export const TO_MEND = Object.entries(MEND_LABEL) as [ToMend, string][];

export const CATEGORY_LABEL: Record<string, string> = { factory: "공장", warehouse: "창고", land: "토지" };

export const PLACE_UNRESOLVED_LABEL: Record<
  NonNullable<Listing["parcels"][number]["place_unresolved_reason"]>,
  string
> = { pending: "아직 찾는 중입니다.", no_place_id: "이 번호의 필지를 찾지 못했습니다." };

/** Where a listing is: its address, or its first parcel's number while that is not known, and how many parcels more. */
export function placeText({ address, pnu, parcels }: { address: string | null; pnu: string; parcels: number }): string {
  const at = address ?? (pnu ? formatPnu(pnu) : "모름");
  return parcels > 1 ? `${at} 외 ${parcels - 1}필지` : at;
}

/** {@link placeText} of a listing read whole. */
export const whereText = ({ address, listing: { parcels } }: Pick<ListingView, "address" | "listing">): string =>
  placeText({ address, pnu: parcels[0]?.pnu ?? "", parcels: parcels.length });

/** What the lister answered they offer, in the form's words. */
const SCOPE_LABEL: Record<Listing["deal_type"], Record<NonNullable<Listing["scope"]>, string>> = {
  sale: { all: "땅과 건물 전부", building_only: "건물만 (땅 제외)", part: "호실·일부" },
  lease: { all: "건물 전부", building_only: "건물만", part: "호실·일부" },
};

/** The lister's answer in a few words: "호실·일부". */
export const scopeText = ({ scope, category, deal_type }: Pick<Listing, "scope" | "category" | "deal_type">): string =>
  category === "land" ? "토지" : scope ? SCOPE_LABEL[deal_type][scope] : "답 없음";

/** What the listing offers: the lister's answer, then space by space: "호실·일부: 건물 일부 2층 84㎡ 203호". */
export function offeredText(listing: Pick<Listing, "scope" | "category" | "deal_type" | "spaces">): string {
  const lines = listing.spaces.map((space) => {
    if (space.unit_id) return "호실";
    const floors = space.floors
      ?.map(({ floor_kind, floor_number }) =>
        floor_kind === "rooftop" ? "옥탑" : `${floor_kind === "basement" ? "지하 " : ""}${floor_number}층`,
      )
      .join("·");
    const said = [floors, space.area_m2 && formatAreaM2(space.area_m2), space.name].filter(Boolean);
    return said.length > 0 ? `건물 일부 ${said.join(" ")}` : "건물";
  });
  // A floor offered whole is a line for each of its units, all said alike.
  const each = [...new Set(lines)].map((line) => {
    const count = lines.filter((other) => other === line).length;
    return count > 1 ? `${line} ${count}개` : line;
  });
  return each.length > 0 ? `${scopeText(listing)}: ${each.join(", ")}` : scopeText(listing);
}

/** A parcel under the listing's buildings that it leaves out: its number and area, to hold against the deed. */
export function leftOutText({ pnu, area_m2 }: LeftOut): string {
  return pnu
    ? `${formatPnu(pnu)} · ${area_m2 ? formatAreaM2(area_m2) : "면적 모름"}`
    : "지번을 불러오지 못했습니다. 지금은 없는 필지일 수 있습니다.";
}

const won = (value: number | undefined) => (value === undefined ? "가격 없음" : formatPriceKrw(value));

/** The asking price: the sale price, or deposit and monthly rent. */
export function priceText(listing: ListingHead): string {
  return listing.deal_type === "sale"
    ? `매매 ${won(listing.sale_price_krw)}`
    : `임대 보증금 ${won(listing.deposit_krw)} / 월세 ${won(listing.monthly_rent_krw)}`;
}

/** The listing in one line: "공장 · 매매 12억원". */
export function listingTitle(listing: ListingHead): string {
  return `${(listing.category && CATEGORY_LABEL[listing.category]) || "매물"} · ${priceText(listing)}`;
}

/** What a refused look or decision means to staff. */
export const listingRefusal = (error: Error): string => refusal(error, { 403: noRight("매물 검토와 신고를 다룰") });
