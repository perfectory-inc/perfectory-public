/**
 * The listing form's quick checks and the body it sends: the listing contract's fields, the deal's amounts only.
 * The platform is the judge; these only hold the form's feedback and mapping.
 */

import { describe, expect, it } from "vitest";
import type { Listing } from "@/lib/listings/platform";
import {
  type CreateListingFormValues,
  createListingBody,
  createListingSchema,
  editListingBody,
  listingFormValues,
} from "@/lib/listings/schema";

const PARCEL = "9999900101100010000";
const OTHER = "9999900101100020000";

const sale = {
  pnus: ["9999900101100010000"],
  category: "factory",
  unit_only: false,
  deal_type: "sale",
  sale_price_krw: 500_000_000,
  deposit_krw: null,
  monthly_rent_krw: null,
  price_negotiable: false,
  visibility: "public",
  description: "합성 설명",
} satisfies CreateListingFormValues;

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

  it("refuses a listing on no parcel and an unchosen category", () => {
    expect(failedFields({ ...sale, pnus: [], category: "" })).toEqual(["pnus", "category"]);
  });
});

describe("createListingBody", () => {
  it("sends the contract's fields, the parcel as the one primary asset, the description as a document", () => {
    const body = createListingBody({ ...sale, deposit_krw: 1 });
    expect(body).toMatchObject({
      category: "factory",
      asset_type: "building",
      deal_type: "sale",
      visibility: "public",
      sale_price_krw: 500_000_000,
      primary_pnu: PARCEL,
      assets: [{ asset_type: "building", is_primary: true, order_number: 0, pnu: PARCEL }],
      description: {
        type: "doc",
        content: [{ type: "paragraph", content: [{ type: "text", text: "합성 설명" }] }],
      },
    });
    // A sale sends no lease amount, even one the form still holds.
    expect(body).not.toHaveProperty("deposit_krw");
    // The platform sets the deal's way from who lists it.
    expect(body).not.toHaveProperty("transaction_method");
  });

  it("says what is offered from the category and whether it is one unit", () => {
    const type = (over: Partial<CreateListingFormValues>) =>
      createListingBody({ ...sale, ...over }).asset_type;
    expect(type({ category: "warehouse" })).toBe("building");
    expect(type({ unit_only: true })).toBe("unit");
    expect(type({ category: "land", unit_only: true })).toBe("land");
  });

  it("adds the land of each parcel after the first", () => {
    expect(createListingBody({ ...sale, pnus: [PARCEL, OTHER] }).assets).toEqual([
      { asset_type: "building", is_primary: true, order_number: 0, pnu: PARCEL },
      { asset_type: "land", is_primary: false, order_number: 1, pnu: OTHER },
    ]);
  });

  it("sends an empty document for an empty description", () => {
    expect(createListingBody({ ...sale, description: "  " }).description).toEqual({
      type: "doc",
      content: [],
    });
  });
});

describe("editListingBody", () => {
  const listing = {
    ...createListingBody({ ...sale, description: "첫 줄\n둘째 줄" }),
    listing_id: "00000000-0000-7000-8000-000000000001",
    version: 3,
    status: "draft",
    transaction_method: "brokerage",
    listing_source: "import",
    assets: [{ asset_type: "building", is_primary: true, order_number: 0, place_id: "p_1" }],
  } as unknown as Listing;

  it("reads the listing back as the form's values", () => {
    expect(listingFormValues(listing)).toEqual({ ...sale, description: "첫 줄\n둘째 줄" });
  });

  it("keeps what the form cannot show and sends the photos in their order", () => {
    const body = editListingBody(listing, listingFormValues(listing), ["b", "a"]);
    expect(body).toMatchObject({
      transaction_method: "brokerage",
      listing_source: "import",
      assets: listing.assets,
      description: listing.description,
      photos: ["b", "a"],
    });
  });

  it("drops the amounts a changed deal no longer names and the assets of a changed parcel", () => {
    const body = editListingBody(
      listing,
      {
        ...listingFormValues(listing),
        pnus: [OTHER],
        deal_type: "lease",
        deposit_krw: 1,
        monthly_rent_krw: 2,
      },
      [],
    );
    expect(body).not.toHaveProperty("sale_price_krw");
    expect(body.assets).toEqual([
      { asset_type: "building", is_primary: true, order_number: 0, pnu: OTHER },
    ]);
  });

  it("keeps what a listing says of the parcels still chosen", () => {
    const land = { asset_type: "land", is_primary: true, order_number: 0, pnu: PARCEL };
    const building = {
      asset_type: "building",
      is_primary: false,
      order_number: 1,
      pnu: PARCEL,
      building_options: { floor_height_m: 8 },
    };
    // A factory listed by its land, as the imported ones are.
    const listed = { ...listing, asset_type: "land", assets: [land, building] } as Listing;
    const values = listingFormValues(listed);
    expect(editListingBody(listed, values, [])).toMatchObject({
      asset_type: "land",
      assets: [land, building],
    });
    expect(editListingBody(listed, { ...values, pnus: [PARCEL, OTHER] }, []).assets).toEqual([
      land,
      building,
      { asset_type: "land", is_primary: false, order_number: 2, pnu: OTHER },
    ]);
    expect(editListingBody(listed, { ...values, pnus: [OTHER] }, []).assets).toEqual([
      { ...land, pnu: OTHER },
    ]);
    expect(editListingBody(listed, { ...values, unit_only: true }, []).assets).toEqual([
      { ...land, asset_type: "unit" },
    ]);
  });
});
