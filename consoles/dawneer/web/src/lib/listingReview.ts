// What the listing review screens say about a listing version.
import { formatAreaM2, formatPnu, formatPriceKrw, formatTime } from "@perfectory/korean";
import type { BadgeColor } from "@perfectory/ui";

import { ApiError, type Listing, type PlaceParcel } from "../api/client";

export const LISTING_STATUS: Record<Listing["status"], [BadgeColor, string]> = {
  draft: ["grey", "쓰는 중"],
  in_review: ["yellow", "검토 대기"],
  rejected: ["red", "돌려보냄"],
  published: ["green", "공개 중"],
  paused: ["yellow", "멈춤"],
  closed: ["grey", "내림"],
};

/** Who sees a published listing, as its lister chose: the words of the lister's own form, and what publishing does. */
export const VISIBILITY: Record<Listing["visibility"], [label: string, published: string]> = {
  public: ["전체 공개", "누구나 바로 볼 수 있습니다."],
  verified_business: ["인증 사업자만", "인증한 사업자만 볼 수 있습니다. 매물을 올린 회원이 그렇게 골랐습니다."],
  private: ["비공개", "올린 쪽만 봅니다. 매물을 올린 회원이 비공개로 골랐습니다."],
};

const CATEGORY_LABEL: Record<string, string> = {
  factory: "공장",
  warehouse: "창고",
  land: "토지",
};
const ASSET_TYPE_LABEL: Record<Listing["asset_type"], string> = {
  building: "건물",
  land: "토지",
  unit: "호실",
};

export const PLACE_UNRESOLVED_LABEL: Record<NonNullable<Listing["place_unresolved_reason"]>, string> = {
  pending: "아직 찾는 중입니다.",
  no_place_id: "이 번호의 필지를 찾지 못했습니다.",
};

/** What the lister answered they offer, in the form's words. */
const SCOPE_LABEL: Record<Listing["deal_type"], Record<NonNullable<Listing["scope"]>, string>> = {
  sale: { all: "땅과 건물 전부", building_only: "건물만 (땅 제외)", part: "호실·일부" },
  lease: { all: "건물 전부", building_only: "건물만", part: "호실·일부" },
};

/** The lister's answer in a few words: "호실·일부". */
export const scopeText = ({ scope, category, deal_type }: Pick<Listing, "scope" | "category" | "deal_type">): string =>
  category === "land" ? ASSET_TYPE_LABEL.land : scope ? SCOPE_LABEL[deal_type][scope] : "답 없음";

/** What the listing offers: the lister's answer, then asset by asset: "호실·일부: 건물 일부 2층 84㎡ 203호". */
export function offeredText(listing: Pick<Listing, "scope" | "category" | "deal_type" | "assets">): string {
  const lines = listing.assets.map(({ asset_type, part }) => {
    const floors = part?.floors
      ?.map(({ floor_kind, floor_number }) =>
        floor_kind === "rooftop" ? "옥탑" : `${floor_kind === "basement" ? "지하 " : ""}${floor_number}층`,
      )
      .join("·");
    const area = part?.area_m2 ? formatAreaM2(part.area_m2) : null;
    const said = [ASSET_TYPE_LABEL[asset_type], part && "일부", floors, area, part?.unit_name];
    return said.filter(Boolean).join(" ");
  });
  // A floor offered whole is a line for each of its units, all said alike.
  const each = [...new Set(lines)].map((line) => {
    const count = lines.filter((other) => other === line).length;
    return count > 1 ? `${line} ${count}개` : line;
  });
  if (listing.category === "land") return each.join(", ");
  return `${scopeText(listing)}: ${each.join(", ")}`;
}

/** A parcel under the listing's buildings that it leaves out: its number and area, to hold against the deed. */
export function leftOutText({ pnu, area_m2 }: PlaceParcel): string {
  return `${formatPnu(pnu)} · ${area_m2 ? formatAreaM2(area_m2) : "면적 모름"}`;
}

const won = (value: number | undefined) => (value === undefined ? "가격 없음" : formatPriceKrw(value));

/** The asking price: the sale price, or deposit and monthly rent. */
export function priceText(listing: Listing): string {
  return listing.deal_type === "sale"
    ? `매매 ${won(listing.sale_price_krw)}`
    : `임대 보증금 ${won(listing.deposit_krw)} / 월세 ${won(listing.monthly_rent_krw)}`;
}

/** The listing in one line: "공장 · 매매 12억원". */
export function listingTitle(listing: Listing): string {
  return `${(listing.category && CATEGORY_LABEL[listing.category]) || "매물"} · ${priceText(listing)}`;
}

type ProseNode = { text?: unknown; content?: unknown };

/** The description's text (a ProseMirror document): blocks on their own lines, a block's runs joined. */
export function descriptionText(doc: unknown): string {
  const node = (doc ?? {}) as ProseNode;
  if (typeof node.text === "string") return node.text;
  if (!Array.isArray(node.content)) return "";
  const inline = node.content.some((child) => typeof (child as ProseNode)?.text === "string");
  return node.content
    .map(descriptionText)
    .filter((t) => t !== "")
    .join(inline ? "" : "\n");
}

/** Why a listing may not be published now, by the listing API's reason: its lister's standing, not the reviewer's. */
const LISTER_REFUSAL: Record<string, string> = {
  posting_restricted: "이 매물을 낸 회원이나 사무소·사업자가 올리기 제한 중이라 공개할 수 없습니다.",
  office_suspended: "이 매물을 낸 사무소가 휴업이나 업무정지 중이라 공개할 수 없습니다.",
  office_closed: "이 매물을 낸 사무소가 폐업해 공개할 수 없습니다.",
  business_suspended: "이 매물을 낸 사업자가 휴업 중이라 공개할 수 없습니다.",
  business_closed: "이 매물을 낸 사업자가 폐업해 공개할 수 없습니다.",
  lister_left: "이 매물을 낸 회원이 지금 그 사무소나 사업자의 소속이 아니라 공개할 수 없습니다.",
};

/** What a refused transition means to the reviewer, by the listing API's reason or else its status. */
export function listingRefusal(error: Error): string {
  if (!(error instanceof ApiError)) return error.message;
  const { status, reason, until } = error;
  const lister = reason && LISTER_REFUSAL[reason];
  if (lister) {
    return until ? `${lister} 제한은 ${formatTime(until)}에 끝납니다.` : lister;
  }
  if (reason === "paper_unpainted") {
    return "주민등록번호를 아직 다 가리지 않은 서류가 있습니다. 올린 서류를 열어 먼저 가려 주세요.";
  }
  if (reason === "title_deed_unopened") {
    return "이 매물의 등기부를 아직 열어 보지 않았습니다. 등기부를 열어 확인해 주세요. 올린 등기부가 없으면 돌려보내 주세요.";
  }
  if (reason === "owner_uncovered") {
    return "동의가 확인되지 않은 소유자가 있습니다. 소유자마다 본인이거나, 그 사람의 위임장과 인감증명서가 있어야 합니다.";
  }
  switch (status) {
    case 403:
      return "매물을 검토할 권한이 없습니다. 관리자에게 권한을 받아 주세요.";
    case 404:
      return "매물이 없습니다.";
    case 409:
      return "지금은 검토를 기다리는 매물이 아닙니다. 이미 처리됐을 수 있습니다.";
    case 412:
      return "그 사이 매물이 바뀌었습니다. 바뀐 내용을 보고 다시 결정해 주세요.";
    case 422:
      return "돌려보내는 이유를 적어 주세요.";
    case 503:
      return "매물 서비스가 답하지 않았습니다. 잠시 뒤 다시 해 주세요.";
    default:
      return error.message;
  }
}
