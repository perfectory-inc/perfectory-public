import { describe, expect, it } from "vitest";

import { ApiError, type Listing, type ListingState } from "../api/client";
import {
  descriptionText,
  leftOutText,
  listingRefusal,
  listingStatus,
  listingTitle,
  offeredText,
  whereText,
} from "./listingReview";

const state = { publication: "unpublished", revision: "none", closed_reason: null, hidden: null };
const parcel = (pnu: string) => ({ pnu, place_id: null, place_unresolved_reason: null });

describe("listing review labels", () => {
  it("states what the public is shown and, beside it, what is being changed", () => {
    const said = (changed: object) => listingStatus({ ...state, ...changed } as ListingState).map(([, label]) => label);
    expect(said({ revision: "in_review" })).toEqual(["검토 대기"]);
    expect(said({ publication: "published", revision: "in_review" })).toEqual(["공개 중", "검토 대기"]);
    expect(said({ publication: "published", hidden: "organization_paused" })).toEqual(["쉬는 중이라 안 보임"]);
    expect(said({ publication: "closed", closed_reason: "reported" })).toEqual(["신고로 내림"]);
  });

  it("says where a listing is by its address, or its parcel's number until that is known", () => {
    const listing = { parcels: [parcel("9999930100100120003"), parcel("9999930100100120004")] } as unknown as Listing;
    expect(whereText({ address: "합성시 합성동 12-3", listing })).toBe("합성시 합성동 12-3 외 1필지");
    expect(whereText({ address: null, listing })).toBe("9999930100 12-3 외 1필지");
  });

  it("states what is offered: the lister's answer, then each space", () => {
    const text = (listing: object) =>
      offeredText({ deal_type: "sale", spaces: [], ...listing } as unknown as Listing);
    const floors = [
      { floor_kind: "basement", floor_number: 1 },
      { floor_kind: "above_ground", floor_number: 1 },
    ];
    const unit = { unit_id: "00000000-0000-8000-8000-000000000711" };
    expect(
      text({ scope: "part", spaces: [{ floors, area_m2: 84, name: "B1" }, unit, unit] }),
    ).toBe("호실·일부: 건물 일부 지하 1층·1층 84㎡ B1, 호실 2개");
    expect(text({ scope: "building_only" })).toBe("건물만 (땅 제외)");
    expect(text({ scope: "all" })).toBe("땅과 건물 전부");
    expect(text({ scope: "all", deal_type: "lease" })).toBe("건물 전부");
    expect(text({ scope: null })).toBe("답 없음");
    expect(text({ scope: null, category: "land" })).toBe("토지");
    expect(leftOutText({ pnu: "9999930100100120003", area_m2: 1000.5 })).toBe("9999930100 12-3 · 1,000.5㎡");
    expect(leftOutText({ pnu: "9999930100100120003", area_m2: null })).toBe("9999930100 12-3 · 면적 모름");
  });

  it("states the price the deal asks", () => {
    expect(
      listingTitle({ category: "factory", deal_type: "sale", sale_price_krw: 1200000000 } as unknown as Listing),
    ).toBe("공장 · 매매 12억원");
    expect(
      listingTitle({ deal_type: "lease", deposit_krw: 10000000, monthly_rent_krw: 500000 } as unknown as Listing),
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

  it("passes on what the service said, and says so when it did not answer", () => {
    expect(listingRefusal(new ApiError(409, "그 사이 바뀌었습니다."))).toBe("그 사이 바뀌었습니다.");
    expect(listingRefusal(new ApiError(502, "x"))).toContain("답하지 않았습니다");
  });
});
