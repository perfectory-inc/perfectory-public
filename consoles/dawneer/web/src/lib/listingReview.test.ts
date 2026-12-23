import { describe, expect, it } from "vitest";

import type { Listing } from "../api/client";
import { descriptionText, priceText, refusalMessage } from "./listingReview";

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
  it("states the price the deal asks", () => {
    expect(
      priceText({
        ...base,
        deal_type: "sale",
        sale_price_krw: 1200000000,
      } as unknown as Listing),
    ).toBe("매매 1,200,000,000원");
    expect(
      priceText({
        ...base,
        deal_type: "lease",
        deposit_krw: 10000000,
        monthly_rent_krw: 500000,
      } as unknown as Listing),
    ).toBe("임대 보증금 10,000,000원 / 월세 500,000원");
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
    expect(refusalMessage(412, "x")).toContain("새 판");
    expect(refusalMessage(403, "x")).toContain("검토자");
    const restricted = refusalMessage(403, "x", "posting_restricted", "2026-12-30T00:00:00Z");
    expect(restricted).toContain("게시 제한");
    expect(restricted).toContain("2026");
    expect(refusalMessage(403, "x", "business_suspended")).toContain("휴업");
    expect(refusalMessage(500, "the server said so")).toBe("the server said so");
  });
});
