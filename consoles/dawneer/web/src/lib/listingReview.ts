// What the listing review screens say about a listing version.
import type { Listing, ReviewedListing } from "../api/client";

export const LISTING_STATUS_LABEL: Record<Listing["status"], string> = {
  draft: "초안",
  in_review: "검토 대기",
  rejected: "반려",
  published: "게시",
  paused: "멈춤",
  closed: "내림",
};

export const CATEGORY_LABEL: Record<string, string> = {
  factory: "공장",
  warehouse: "창고",
  land: "토지",
};
export const ASSET_TYPE_LABEL: Record<Listing["asset_type"], string> = {
  building: "건물",
  land: "토지",
  unit: "호실",
};

const won = (value: number | undefined) => (value === undefined ? "—" : `${value.toLocaleString("ko-KR")}원`);

/** The asking price: the sale price, or deposit and monthly rent. */
export function priceText(listing: Listing): string {
  return listing.deal_type === "sale"
    ? `매매 ${won(listing.sale_price_krw)}`
    : `임대 보증금 ${won(listing.deposit_krw)} / 월세 ${won(listing.monthly_rent_krw)}`;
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

/** What a refused transition means to the reviewer, by the listing API's status. */
export function refusalMessage(status: number, fallback: string): string {
  switch (status) {
    case 403:
      return "검토자 역할(Operator·Admin)이 없습니다.";
    case 404:
      return "매물이 없습니다.";
    case 409:
      return "검토 대기 중인 판이 아닙니다. 이미 처리됐을 수 있습니다.";
    case 412:
      return "그 사이 새 판이 올라왔습니다. 다시 불러와 새 판을 보고 결정하세요.";
    case 422:
      return "반려 사유를 적어 주세요.";
    case 503:
      return "매물 API 가 회원 서비스나 저장소에 닿지 못했습니다. 잠시 뒤 다시 해 주세요.";
    default:
      return fallback;
  }
}

/** Where the listing's parcel is on the map, or why it is on none yet: a lot number written wrong shows here. */
export function locationText(location: ReviewedListing["location"]): string {
  switch (location?.status) {
    case undefined:
      return "필지를 적지 않은 매물";
    case "found":
      return `찾음${location.point ? ` (위도 ${location.point[1]}, 경도 ${location.point[0]})` : ""}`;
    case "looking":
      return "찾는 중 (접수 뒤 약 3분)";
    case "no_parcel":
      return "없음 — 이 PNU 의 필지가 없습니다. 지번이 맞는지 확인하세요.";
    case "no_marker":
      return "없음 — 필지는 있지만 지도에 놓을 점이 없습니다.";
  }
}
