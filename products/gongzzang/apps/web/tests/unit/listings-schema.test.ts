/**
 * What is still lacking of a listing's answers and the body they make: the listing contract's fields, the deal's amounts
 * only. The platform is the judge; these only hold the screen's feedback and mapping.
 */

import { describe, expect, it } from "vitest";
import { firstLacking, isSaid, lacksOf, stepAfter } from "@/lib/listings/answers";
import type { Listing } from "@/lib/listings/platform";
import {
  answersOf,
  createListingBody,
  editListingBody,
  newPlace,
  ofCategory,
  ofDeal,
  offeredAt,
  ofScope,
  type Place,
  type SaidAnswers,
  type Space,
  withSpaces,
} from "@/lib/listings/schema";

const PARCEL = "9999900101100010000";
const OTHER = "9999900101100020000";

/** A parcel whose register names two buildings, both offered. */
const factory: Place = {
  pnu: PARCEL,
  utilities: {},
  spaces: offeredAt(PARCEL, "all", { keys: ["99999-1", "99999-2"], divided: false }),
};

const sale = {
  places: [{ ...factory, spaces: [{ pnu: PARCEL }] }],
  category: "factory",
  deal_type: "sale",
  scope: "all",
  kept: [],
  sale_price_krw: 500_000_000,
  deposit_krw: null,
  monthly_rent_krw: null,
  price_negotiable: false,
  visibility: "public",
  photos: [],
  description: "합성 설명",
} satisfies SaidAnswers;

describe("what is lacking", () => {
  it("is nothing of a sale with its price", () => {
    expect(lacksOf(sale)).toEqual({});
    expect(isSaid(sale)).toBe(true);
  });

  it("is a sale's price, and a lease's deposit and rent", () => {
    expect(lacksOf({ ...sale, sale_price_krw: null })).toEqual({ sale_price_krw: "sale_price" });
    expect(lacksOf({ ...sale, sale_price_krw: 0 })).toEqual({ sale_price_krw: "sale_price" });
    const lease = { ...sale, deal_type: "lease", sale_price_krw: null } as const;
    expect(lacksOf(lease)).toEqual({ deposit_krw: "deposit", monthly_rent_krw: "monthly_rent" });
    // A lease of only a deposit or of only a rent, not of neither.
    expect(lacksOf({ ...lease, deposit_krw: 300_000_000, monthly_rent_krw: 0 })).toEqual({});
    expect(lacksOf({ ...lease, deposit_krw: 0, monthly_rent_krw: 5_000_000 })).toEqual({});
    expect(lacksOf({ ...lease, deposit_krw: 0, monthly_rent_krw: 0 })).toEqual({
      deposit_krw: "lease_free",
    });
  });

  it("is the address and the kind, the first question unanswered", () => {
    const none = { ...sale, places: [], category: null };
    expect(lacksOf(none)).toEqual({ category: "category", places: "places" });
    expect(firstLacking(none)).toBe("kind");
  });

  it("is what a factory's listing offers, and nothing of land or of a listing never asked", () => {
    expect(lacksOf({ ...sale, scope: null })).toEqual({ scope: "scope" });
    expect(lacksOf({ ...sale, scope: "unsaid" })).toEqual({});
    const land = { category: "land" as const, places: [newPlace(PARCEL, true)], scope: null };
    expect(lacksOf({ ...sale, ...land })).toEqual({});
  });

  it("is where the part is, once its register is read", () => {
    const at = (spaces: Place["spaces"]) => ({
      ...sale,
      scope: "part" as const,
      places: [factory, { pnu: OTHER, utilities: {}, spaces }],
    });
    // Waited for, not lacking: it is neither said nor asked for.
    expect([lacksOf(at(null)), isSaid(at(null))]).toEqual([{}, false]);
    expect(lacksOf(at([]))).toEqual({ part: "where" });
    expect(lacksOf(at([{ pnu: OTHER, unsaid: true }]))).toEqual({ part: "part" });
    expect(lacksOf(at([{ pnu: OTHER, name: "305" }]))).toEqual({});
  });

  it("is asked for next when a changed answer took another away, and nothing else is", () => {
    expect(stepAfter("price", sale, false)).toBe("photo");
    expect(stepAfter("price", sale, true)).toBe("check");
    expect(stepAfter("kind", ofDeal(sale, "lease"), true)).toBe("scope");
    expect(stepAfter("scope", ofScope(sale, "part"), true)).toBe("part");
  });
});

describe("createListingBody", () => {
  it("sends the contract's fields, the parcels and what is offered on them, the description as a document", () => {
    const body = createListingBody({ ...sale, deposit_krw: 1 });
    expect(body).toMatchObject({
      category: "factory",
      deal_type: "sale",
      visibility: "public",
      sale_price_krw: 500_000_000,
      parcels: [{ pnu: PARCEL }],
      spaces: [{ pnu: PARCEL }],
      description: {
        type: "doc",
        content: [{ type: "paragraph", content: [{ type: "text", text: "합성 설명" }] }],
      },
    });
    // A sale sends no lease amount, even one still written.
    expect(body).not.toHaveProperty("deposit_krw");
    // The platform sets the deal's way from who lists it.
    expect(body).not.toHaveProperty("transaction_method");
  });

  it("sends every building of a parcel by its register number", () => {
    const body = createListingBody({ ...sale, places: [factory] });
    expect(body.parcels).toEqual([{ pnu: PARCEL }]);
    expect(body.spaces).toEqual([
      { pnu: PARCEL, building_register_key: "99999-1" },
      { pnu: PARCEL, building_register_key: "99999-2" },
    ]);
  });

  it("sends the answer, and as land alone an address without a building beside one with them", () => {
    const sent = (scope: SaidAnswers["scope"], other: Space = { pnu: OTHER }) => {
      const places = [factory, { pnu: OTHER, utilities: {}, spaces: [other] }];
      const body = createListingBody({ ...sale, scope, places });
      expect(body.parcels).toEqual([{ pnu: PARCEL }, { pnu: OTHER }]);
      return [body.scope, (body.spaces as Space[]).some(({ pnu }) => pnu === OTHER)];
    };
    expect(sent("all")).toEqual(["all", false]);
    expect(sent("building_only")).toEqual(["building_only", true]);
    expect(sent("all", { pnu: OTHER, facilities: { floor_height_m: 8 } })).toEqual(["all", true]);
    // The only address keeps the building its register does not name.
    expect(createListingBody(sale).spaces).toEqual([{ pnu: PARCEL }]);
    expect(createListingBody({ ...sale, scope: "unsaid" })).not.toHaveProperty("scope");
    const land = { places: [newPlace(PARCEL, true)], category: "land" as const, scope: null };
    expect(createListingBody({ ...sale, ...land })).toMatchObject({ scope: "all", spaces: [] });
  });

  it("sends the units chosen by their ids, and a part of a building as it was written", () => {
    const unit = { pnu: PARCEL, unit_id: "00000000-0000-8000-8000-000000000711" };
    const part = {
      pnu: OTHER,
      floors: [{ floor_kind: "basement" as const, floor_number: 1 }],
      area_m2: 33.5,
    };
    expect(
      createListingBody({
        ...sale,
        scope: "part",
        places: [
          { pnu: PARCEL, utilities: {}, spaces: [unit] },
          { pnu: OTHER, utilities: {}, spaces: [part] },
        ],
      }).spaces,
    ).toEqual([unit, part]);
  });

  it("sends the parcels kept only where the land goes with the buildings", () => {
    const sent = (changes: Partial<SaidAnswers>) =>
      createListingBody({ ...sale, kept: ["p_2"], ...changes }).excluded_place_ids;
    expect(sent({})).toEqual(["p_2"]);
    expect(sent({ kept: [] })).toBeUndefined();
    expect(sent({ scope: "building_only" })).toBeUndefined();
    expect(sent({ scope: "part" })).toBeUndefined();
    const land = { places: [newPlace(PARCEL, true)], category: "land" as const, scope: null };
    expect(sent(land)).toBeUndefined();
    const held = {
      excluded_place_ids: ["p_2"],
      parcels: [],
      spaces: [],
    } as unknown as Listing;
    expect(editListingBody(held, sale)).not.toHaveProperty("excluded_place_ids");
  });

  it("sends an empty document for an empty description", () => {
    expect(createListingBody({ ...sale, description: "  " }).description).toEqual({
      type: "doc",
      content: [],
    });
  });
});

/** The answers of a listing that says its category and its deal. */
const said = (...of: Parameters<typeof answersOf>) => answersOf(...of) as SaidAnswers;

describe("editListingBody", () => {
  const listing = {
    ...createListingBody({ ...sale, description: "첫 줄\n둘째 줄" }),
    listing_id: "00000000-0000-7000-8000-000000000001",
    version: 3,
    transaction_method: "brokerage",
    listing_source: "import",
    parcels: [{ pnu: PARCEL, place_id: "p_1", water_available: true }],
    spaces: [{ space_id: "00000000-0000-8000-8000-000000000001", pnu: PARCEL }],
  } as unknown as Listing;

  it("reads the listing back as its answers", () => {
    expect(answersOf(listing)).toEqual({
      ...sale,
      places: [{ pnu: PARCEL, utilities: { water_available: true }, spaces: listing.spaces }],
      description: "첫 줄\n둘째 줄",
    });
    expect(answersOf({ ...listing, scope: undefined }).scope).toBe("unsaid");
  });

  it("keeps what the screen cannot show and sends the photos in their order", () => {
    const photos = ["b", "a"].map((key) => ({ key, src: "" }));
    const body = editListingBody(listing, said(listing, photos));
    expect(body).toMatchObject({
      transaction_method: "brokerage",
      listing_source: "import",
      parcels: listing.parcels,
      spaces: listing.spaces,
      description: listing.description,
      photos: ["b", "a"],
    });
  });

  it("drops the amounts a changed deal no longer names and the lines of a changed parcel", () => {
    const body = editListingBody(
      { ...listing, whole_company: true },
      {
        ...said(listing),
        places: [newPlace(OTHER, true)],
        deal_type: "lease",
        deposit_krw: 1,
        monthly_rent_krw: 2,
      },
    );
    expect(body).not.toHaveProperty("sale_price_krw");
    expect(body).not.toHaveProperty("whole_company");
    expect(body).toMatchObject({ parcels: [{ pnu: OTHER }], spaces: [] });
  });

  it("shows every line of an imported listing, and an edit of one leaves the others as they were", () => {
    const [here] = listing.parcels;
    const first = {
      space_id: "00000000-0000-8000-8000-000000000001",
      pnu: PARCEL,
      building_register_key: "99999-1",
      floor_height_m: 8,
      industry_codes: ["99"],
    };
    const second = { ...first, pnu: OTHER, building_register_key: "99999-2" };
    const listed = {
      ...listing,
      parcels: [here, { pnu: OTHER, place_unresolved_reason: "pending" }],
      spaces: [second, first],
    } as Listing;
    const values = said(listed);
    expect(values.places).toEqual([
      { pnu: PARCEL, utilities: { water_available: true }, spaces: [first] },
      { pnu: OTHER, utilities: {}, spaces: [second] },
    ]);
    // Nothing changed: the lines go back as they came, in their order.
    expect(editListingBody(listed, values)).toMatchObject({
      parcels: listed.parcels,
      spaces: [second, first],
    });
    expect(editListingBody(listed, { ...values, places: values.places.slice(0, 1) })).toMatchObject(
      { parcels: [{ pnu: PARCEL, water_available: true }], spaces: [first] },
    );
  });
});

describe("another answer", () => {
  it("offers land when the category becomes land, and buildings to be read when it no longer is", () => {
    const land = ofCategory({ ...sale, places: [factory] }, "land");
    expect(land).toMatchObject({ scope: null, places: [{ pnu: PARCEL, spaces: [] }] });
    const back = ofCategory(land, "warehouse");
    // Its buildings are asked of the register again; what was written of them comes back with them.
    expect(back).toMatchObject({ places: [{ spaces: null, before: factory.spaces }] });
    // A factory and the land beside it stay as they are when it is called a warehouse.
    const both = { ...sale, places: [factory, newPlace(OTHER, true)] };
    expect(ofCategory(both, "warehouse")).toEqual({ ...both, category: "warehouse" });
  });

  it("gives a building taken off back as it was written", () => {
    const high = {
      pnu: PARCEL,
      building_register_key: "99999-1",
      facilities: { floor_height_m: 8 },
    };
    const place = withSpaces({ ...factory, spaces: [high] }, null);
    const read = { keys: ["99999-1", "99999-2"], divided: false };
    expect(offeredAt(PARCEL, "all", read, place.before)).toEqual([
      high,
      { pnu: PARCEL, building_register_key: "99999-2" },
    ]);
  });
});
