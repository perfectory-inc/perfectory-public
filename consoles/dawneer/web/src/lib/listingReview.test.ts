import { describe, expect, it } from "vitest";

import { ApiError, type Listing } from "../api/client";
import { descriptionText, leftOutText, listingRefusal, listingTitle, offeredText } from "./listingReview";

const base = {
  listing_id: "00000000-0000-7000-8000-000000000001",
  status: "in_review",
  version: 3,
  updated_at: "2026-12-19T00:00:00Z",
  asset_type: "land",
  transaction_method: "direct",
  assets: [],
} as const;

describe("listing review labels", () => {
  it("states what is offered: the lister's answer, then each asset", () => {
    const text = (listing: object) => offeredText({ deal_type: "sale", ...listing } as unknown as Listing);
    const floors = [
      { floor_kind: "basement", floor_number: 1 },
      { floor_kind: "above_ground", floor_number: 1 },
    ];
    const part = { asset_type: "building", part: { floors, area_m2: 84, unit_name: "B1" } };
    const unit = { asset_type: "unit", unit_id: "00000000-0000-8000-8000-000000000711" };
    const building = { asset_type: "building" };
    expect(text({ scope: "part", assets: [part, unit] })).toBe("호실·일부: 건물 일부 지하 1층·1층 84㎡ B1, 호실");
    expect(text({ scope: "building_only", assets: [building] })).toBe("건물만 (땅 제외): 건물");
    expect(text({ scope: "all", assets: [building, building] })).toBe("땅과 건물 전부: 건물 2개");
    expect(leftOutText({ pnu: "9999930100100120003", area_m2: 1000.5 })).toBe("9999930100 12-3 · 1,000.5㎡");
    expect(leftOutText({ pnu: "9999930100100120003", area_m2: null })).toBe("9999930100 12-3 · 면적 모름");
    expect(text({ scope: "all", deal_type: "lease", assets: [building] })).toBe("건물 전부: 건물");
    expect(text({ assets: [building] })).toBe("답 없음: 건물");
    expect(text({ scope: "all", category: "land", assets: [{ asset_type: "land" }] })).toBe("토지");
  });

  it("states the price the deal asks", () => {
    expect(
      listingTitle({
        ...base,
        category: "factory",
        deal_type: "sale",
        sale_price_krw: 1200000000,
      } as unknown as Listing),
    ).toBe("공장 · 매매 12억원");
    expect(
      listingTitle({
        ...base,
        deal_type: "lease",
        deposit_krw: 10000000,
        monthly_rent_krw: 500000,
      } as unknown as Listing),
    ).toBe("매물 · 임대 보증금 1,000만원 / 월세 500,000원");
  });

  it("reads a description's blocks as lines", () => {
    const doc = {
      type: "doc",
      content: [
        { type: "paragraph", content: [{ text: "첫 " }, { text: "줄" }] },
        { type: "paragraph", content: [{ text: "둘째 줄" }] },
      ],
    };
    expect(descriptionText(doc)).toBe("첫 줄\n둘째 줄");
    expect(descriptionText(undefined)).toBe("");
  });

  it("explains a moved version and a missing role, and passes anything else through", () => {
    expect(listingRefusal(new ApiError(412, "x"))).toContain("바뀐 내용");
    expect(listingRefusal(new ApiError(403, "x"))).toContain("권한");
    const restricted = listingRefusal(new ApiError(403, "x", "posting_restricted", "2026-12-30T00:00:00Z"));
    expect(restricted).toContain("올리기 제한");
    expect(restricted).toContain("2026");
    expect(listingRefusal(new ApiError(403, "x", "business_suspended"))).toContain("휴업");
    expect(listingRefusal(new ApiError(409, "x", "owner_uncovered"))).toContain("소유자마다");
    expect(listingRefusal(new ApiError(500, "the server said so"))).toBe("the server said so");
  });
});
