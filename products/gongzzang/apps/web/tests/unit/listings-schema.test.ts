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
  newAsset,
  newPlace,
  offeredAt,
  type Place,
  placesFor,
  scopeOf,
} from "@/lib/listings/schema";

const PARCEL = "9999900101100010000";
const OTHER = "9999900101100020000";

/** A parcel whose register names two buildings, both offered. */
const factory: Place = {
  pnu: PARCEL,
  assets: offeredAt(PARCEL, "all", { keys: ["99999-1", "99999-2"], divided: false }),
};

const sale = {
  places: [{ ...factory, assets: [newAsset("building", PARCEL)] }],
  category: "factory",
  deal_type: "sale",
  scope: "all",
  kept: [],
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

  it("takes a lease of only a deposit or of only a rent, not of neither", () => {
    const lease = { ...sale, deal_type: "lease", sale_price_krw: null };
    expect(failedFields({ ...lease, deposit_krw: 300_000_000, monthly_rent_krw: 0 })).toEqual([]);
    expect(failedFields({ ...lease, deposit_krw: 0, monthly_rent_krw: 5_000_000 })).toEqual([]);
    expect(failedFields({ ...lease, deposit_krw: 0, monthly_rent_krw: 0 })).toEqual([
      "deposit_krw",
    ]);
    expect(failedFields({ ...sale, sale_price_krw: 0 })).toEqual(["sale_price_krw"]);
  });

  it("refuses a listing on no parcel and an unchosen category", () => {
    expect(failedFields({ ...sale, places: [], category: "" })).toEqual(["places", "category"]);
  });

  it("asks what a factory's listing offers, and nothing of land or of a listing never asked", () => {
    expect(failedFields({ ...sale, scope: null })).toEqual(["scope"]);
    expect(failedFields({ ...sale, scope: "unsaid" })).toEqual([]);
    const land = { category: "land", places: [newPlace(PARCEL, true)], scope: null };
    expect(failedFields({ ...sale, ...land })).toEqual([]);
  });

  it("refuses an address whose buildings are not read yet, or with nothing picked of its part", () => {
    const at = (assets: Place["assets"]) => ({
      ...sale,
      scope: "part",
      places: [factory, { pnu: OTHER, assets }],
    });
    const only = (part: object) => [{ ...newAsset("building", OTHER), part }];
    expect(failedFields(at(null))).toEqual(["places"]);
    expect(failedFields(at([]))).toEqual(["places"]);
    expect(failedFields(at(only({})))).toEqual(["places"]);
    expect(failedFields(at(only({ unit_name: "305" })))).toEqual([]);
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

  it("sends every building of a parcel by its register number, and no asset for the land they stand on", () => {
    const body = createListingBody({ ...sale, places: [factory] });
    expect(body).toMatchObject({ asset_type: "building", primary_pnu: PARCEL });
    expect(body.assets).toEqual([
      {
        asset_type: "building",
        is_primary: true,
        order_number: 0,
        pnu: PARCEL,
        building_register_key: "99999-1",
      },
      {
        asset_type: "building",
        is_primary: false,
        order_number: 1,
        pnu: PARCEL,
        building_register_key: "99999-2",
      },
    ]);
  });

  it("sends the answer, and as land an address without a building beside one with them", () => {
    const bare = newAsset("building", OTHER);
    const sent = (scope: CreateListingFormValues["scope"], other = bare) => {
      const places = [factory, { pnu: OTHER, assets: [other] }];
      const body = createListingBody({ ...sale, scope, places });
      return [body.scope, (body.assets as Listing["assets"]).at(-1)?.asset_type];
    };
    expect(sent("all")).toEqual(["all", "land"]);
    expect(sent("building_only")).toEqual(["building_only", "building"]);
    expect(sent("all", { ...bare, building_options: { floor_height_m: 8 } })[1]).toBe("building");
    // The only address keeps the building its register does not name.
    expect(createListingBody(sale).assets).toMatchObject([{ asset_type: "building" }]);
    expect(createListingBody({ ...sale, scope: "unsaid" })).not.toHaveProperty("scope");
    const land = { places: [newPlace(PARCEL, true)], category: "land" as const, scope: null };
    expect(createListingBody({ ...sale, ...land }).scope).toBe("all");
  });

  it("sends the units chosen by their ids, and a part of a building as it was written", () => {
    const unit = newAsset("unit", PARCEL, { unit_id: "00000000-0000-8000-8000-000000000711" });
    const part = {
      ...newAsset("building", OTHER),
      part: { floors: [{ floor_kind: "basement" as const, floor_number: 1 }], area_m2: 33.5 },
    };
    expect(
      createListingBody({
        ...sale,
        scope: "part",
        places: [
          { pnu: PARCEL, assets: [unit] },
          { pnu: OTHER, assets: [part] },
        ],
      }),
    ).toMatchObject({
      asset_type: "unit",
      assets: [
        { asset_type: "unit", unit_id: unit.unit_id, pnu: PARCEL },
        {
          asset_type: "building",
          part: { floors: [{ floor_kind: "basement", floor_number: 1 }], area_m2: 33.5 },
          pnu: OTHER,
        },
      ],
    });
  });

  it("sends the parcels kept only where the land goes with the buildings", () => {
    const sent = (changes: Partial<CreateListingFormValues>) =>
      createListingBody({ ...sale, kept: ["p_2"], ...changes }).excluded_place_ids;
    expect(sent({})).toEqual(["p_2"]);
    expect(sent({ kept: [] })).toBeUndefined();
    expect(sent({ scope: "building_only" })).toBeUndefined();
    expect(sent({ scope: "part" })).toBeUndefined();
    const land = { places: [newPlace(PARCEL, true)], category: "land" as const, scope: null };
    expect(sent(land)).toBeUndefined();
    const held = { excluded_place_ids: ["p_2"], assets: [] } as unknown as Listing;
    expect(editListingBody(held, sale, [])).not.toHaveProperty("excluded_place_ids");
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
    expect(listingFormValues(listing)).toEqual({
      ...sale,
      places: [{ pnu: PARCEL, assets: listing.assets }],
      description: "첫 줄\n둘째 줄",
    });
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
        places: [newPlace(OTHER, true)],
        deal_type: "lease",
        deposit_krw: 1,
        monthly_rent_krw: 2,
      },
      [],
    );
    expect(body).not.toHaveProperty("sale_price_krw");
    expect(body).toMatchObject({
      asset_type: "land",
      primary_pnu: OTHER,
      assets: [{ asset_type: "land", is_primary: true, order_number: 0, pnu: OTHER }],
    });
  });

  it("shows every asset of an imported listing, and an edit of one leaves the others as they were", () => {
    const land = { asset_type: "land", is_primary: true, order_number: 1, pnu: PARCEL };
    const first = {
      asset_type: "building",
      is_primary: false,
      order_number: 0,
      pnu: PARCEL,
      building_register_key: "99999-1",
      building_options: { floor_height_m: 8, industry_codes: ["99"] },
    };
    const second = { ...first, order_number: 2, pnu: OTHER, building_register_key: "99999-2" };
    const listed = { ...listing, asset_type: "land", assets: [first, land, second] } as Listing;
    const values = listingFormValues(listed);
    expect(values.places).toEqual([
      { pnu: PARCEL, assets: [land, first] },
      { pnu: OTHER, assets: [second] },
    ]);
    // Nothing changed: the assets go back as they came, their order and numbers too.
    expect(editListingBody(listed, values, [])).toMatchObject({
      asset_type: "land",
      assets: [first, land, second],
    });
    expect(
      editListingBody(listed, { ...values, places: values.places.slice(0, 1) }, []).assets,
    ).toEqual([
      { ...land, order_number: 0 },
      { ...first, order_number: 1 },
    ]);
  });
});

describe("scopeOf", () => {
  const at = (asset_type: string, pnu: string, more = {}) => ({ asset_type, pnu, ...more });
  const of = (assets: object[], more = {}) =>
    ({ category: "factory", deal_type: "sale", primary_pnu: PARCEL, assets, ...more }) as Listing;
  const both = [at("land", PARCEL), at("building", PARCEL)];

  it("reads an unanswered sale as all of it only when it lists land under every building", () => {
    expect(scopeOf(of(both))).toBe("all");
    expect(scopeOf(of([at("building", PARCEL)]))).toBeUndefined();
    expect(scopeOf(of([...both, at("building", OTHER)]))).toBeUndefined();
    expect(scopeOf(of([...both, at("unit", PARCEL)]))).toBeUndefined();
    expect(scopeOf(of([at("land", PARCEL)]))).toBeUndefined();
    expect(scopeOf(of(both, { deal_type: "lease" }))).toBeUndefined();
    expect(scopeOf(of(both, { scope: "building_only" }))).toBe("building_only");
  });

  it("starts the edit with that answer, and saving it changes nothing else offered", () => {
    const listing = of(both);
    const values = listingFormValues(listing);
    expect(values.scope).toBe("all");
    expect(editListingBody(listing, values, [])).toMatchObject({ scope: "all", assets: both });
    expect(listingFormValues(of([at("building", PARCEL)])).scope).toBe("unsaid");
  });
});

describe("placesFor", () => {
  it("offers land when the category becomes land, and buildings to be read when it no longer is", () => {
    const land = newPlace(PARCEL, true);
    expect(placesFor("factory", "land", [factory])).toEqual([land]);
    expect(placesFor("land", "warehouse", [land])).toEqual([newPlace(PARCEL, false)]);
    // A factory and the land beside it stay as they are when it is called a warehouse.
    const both = [factory, newPlace(OTHER, true)];
    expect(placesFor("factory", "warehouse", both)).toEqual(both);
  });
});
