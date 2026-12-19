/**
 * The listing form's quick checks and the body it sends: the listing contract's fields, the deal's amounts only.
 * The platform is the judge; these only hold the form's feedback and mapping.
 */

import { describe, expect, it } from "vitest";
import { createListingBody, createListingSchema } from "@/lib/listings/schema";

const sale = {
  pnu: "9999900101100010000",
  category: "factory",
  asset_type: "building",
  deal_type: "sale",
  sale_price_krw: 500_000_000,
  deposit_krw: null,
  monthly_rent_krw: null,
  price_negotiable: false,
  description: "합성 설명",
} as const;

function failedFields(values: unknown): string[] {
  const result = createListingSchema.safeParse(values);
  return result.success ? [] : result.error.issues.map((issue) => issue.path.map(String).join("."));
}

describe("createListingSchema", () => {
  it("passes a sale with its price", () => {
    expect(failedFields(sale)).toEqual([]);
  });

  it("asks a sale for its price and a lease for its deposit and rent", () => {
    expect(failedFields({ ...sale, sale_price_krw: null })).toEqual(["sale_price_krw"]);
    expect(failedFields({ ...sale, deal_type: "lease", sale_price_krw: null })).toEqual([
      "deposit_krw",
      "monthly_rent_krw",
    ]);
  });

  it("refuses a PNU that is not 19 digits and an unchosen category", () => {
    expect(failedFields({ ...sale, pnu: "123", category: "" })).toEqual(["pnu", "category"]);
  });
});

describe("createListingBody", () => {
  it("sends the contract's fields, the parcel as the one primary asset, the description as a document", () => {
    const body = createListingBody({ ...sale, deposit_krw: 1 });
    expect(body).toMatchObject({
      category: "factory",
      asset_type: "building",
      transaction_method: "direct",
      deal_type: "sale",
      sale_price_krw: 500_000_000,
      primary_pnu: sale.pnu,
      assets: [{ asset_type: "building", is_primary: true, order_number: 0, pnu: sale.pnu }],
      description: {
        type: "doc",
        content: [{ type: "paragraph", content: [{ type: "text", text: "합성 설명" }] }],
      },
    });
    // A sale sends no lease amount, even one the form still holds.
    expect(body).not.toHaveProperty("deposit_krw");
  });

  it("sends an empty document for an empty description", () => {
    expect(createListingBody({ ...sale, description: "  " }).description).toEqual({
      type: "doc",
      content: [],
    });
  });
});
