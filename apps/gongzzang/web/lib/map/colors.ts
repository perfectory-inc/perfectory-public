// 지도에 칠하는 색의 정본. 지도 라이브러리의 paint 는 CSS 변수를 읽지 못해 값으로 적는다.

/** 매물 점: 이 지도의 주인공이라 강조색(`packages/ui` 의 blue-600)을 쓴다. */
export const LISTING_POINT_COLOR = "#215bda";
/** 지금 연 땅과 단지의 테두리: 지도의 다른 선과 갈리도록 글자색(grey-900)을 쓴다. */
export const LISTING_OPENED_COLOR = "#131c29";
/** 값 이름표의 테두리(blue-500), 글자(grey-900), 작은 글자(grey-700). */
export const LISTING_TAG_LINE_COLOR = "#3170f9";
export const LISTING_TAG_TEXT_COLOR = "#131c29";
export const LISTING_TAG_MUTED_COLOR = "#4c5866";

/** 실거래 값: 세 해 안, 열 해 안, 그 앞. 오래될수록 글과 테두리가 옅다. 매물의 파랑을 쓰지 않는다. */
export const DEAL_INKS = [
  { text: "#131c29", muted: "#4c5866", line: "#8b95a1", weight: 600 },
  { text: "#4c5866", muted: "#6b7684", line: "#b0b8c1", weight: 500 },
  { text: "#6b7684", muted: "#6b7684", line: "#d1d6db", weight: 400 },
] as const;
export const DEAL_MARK_COLOR = "#6b7684";

/** 지도 layer fill/outline. */
export const MAP_LAYER_COLORS = {
  parcel: { fill: "#10b981", outline: "#059669" }, // emerald-500/600
  admin: { fill: "#9ca3af", outline: "#6b7280" }, // gray-400/500
  complex: { fill: "#3b82f6", outline: "#1d4ed8" }, // blue-500/700
  // 규제 구역 갈래마다 한 색 — 칠은 반투명, 선은 같은 색.
  zoning: {
    greenbelt: "#15803d", // green-700
    urbanPlanningFacility: "#ea580c", // orange-600
    factoryLocation: "#dc2626", // red-600
    agriculturalPromotion: "#ca8a04", // yellow-600
    useDistrict: "#7c3aed", // violet-600
    forest: "#0f766e", // teal-700
  },
} as const;
