// 지도에 칠하는 색의 정본. 지도 라이브러리의 paint 는 CSS 변수를 읽지 못한다. 화면의 색은 theme.css 에 있다.

/** 매물 점: 이 지도의 주인공이라 강조색(theme.css 의 primary-active)을 쓴다. */
export const LISTING_POINT_COLOR = "#a9583e";
/** 지금 연 매물의 점: 다른 점과 갈리도록 글자색(theme.css 의 ink)을 쓴다. */
export const LISTING_OPENED_COLOR = "#141413";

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
