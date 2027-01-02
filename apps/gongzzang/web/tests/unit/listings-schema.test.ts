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
import { movesOn, termsAsked, withMoveIn } from "@/lib/listings/terms";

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
  terms: {},
  visibility: "public",
  advertises: null,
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

describe("what an office's advertisement must say", () => {
  const office: SaidAnswers = { ...sale, advertises: "office" };
  const saying = (facilities: object, terms: SaidAnswers["terms"] = {}): SaidAnswers => ({
    ...office,
    terms,
    places: [{ ...factory, spaces: [{ pnu: PARCEL }, { pnu: PARCEL, facilities }] }],
  });

  it("is when to move in, and of one building its entrance and toilets: none is said too", () => {
    expect(Object.keys(lacksOf(office))).toEqual(["move_in_type", "directions", "toilet_count"]);
    const told = saying({ directions: ["south"], toilet_count: 0 }, { move_in_type: "immediate" });
    expect(lacksOf(told)).toEqual({});
    expect(lacksOf(saying({}, { move_in_type: "date_specified" }))).toHaveProperty(
      "available_from",
    );
  });

  it("is not asked of land or of an owner's own listing, and does not hold an edit back", () => {
    expect(lacksOf({ ...office, category: "land" })).toEqual({});
    expect(lacksOf(sale)).toEqual({});
    expect(isSaid(office)).toBe(true);
  });

  it("asks an old listing without its buildings what is offered, which names them", () => {
    const old = { ...office, scope: "unsaid", places: [{ ...factory, spaces: [] }] } as const;
    expect(firstLacking(old)).toBe("scope");
  });

  it("knows when to move in from who uses it, and leaves what the member wrote", () => {
    const now = { move_in_type: "immediate" } as const;
    const vacant = { occupancy: { kind: "vacant" } } as const;
    const rented = { occupancy: { kind: "tenant_occupied", ends_on: "2099-01-01" } } as const;
    expect(withMoveIn(vacant)).toMatchObject(now);
    const until = { move_in_type: "date_specified", available_from: "2099-01-01" };
    expect(withMoveIn(rented)).toMatchObject(until);
    // What was filled in follows a changed answer; what was written does not.
    expect(withMoveIn({ ...rented, ...now }, { ...vacant, ...now })).toMatchObject(until);
    expect(withMoveIn({ ...rented, ...now }, { ...rented, ...now })).toMatchObject(now);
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

describe("the terms that may be left unsaid", () => {
  const owner = { occupancy: { kind: "owner_occupied" }, leaseback: { months: 12 } } as const;

  it("asks land only who uses it, and a fee of a lease or a unit", () => {
    expect(termsAsked({ ...sale, category: "land" })).toEqual({
      moveIn: false,
      fee: false,
      leaseback: false,
      equipment: false,
    });
    expect(termsAsked(sale)).toMatchObject({ moveIn: true, fee: false, equipment: true });
    expect(termsAsked({ ...sale, deal_type: "lease" }).fee).toBe(true);
    expect(termsAsked({ ...sale, scope: "part" }).fee).toBe(true);
    // One an imported listing came with can be changed, wherever it is asked.
    expect(termsAsked({ ...sale, terms: { management_fee_krw: 0 } }).fee).toBe(true);
  });

  it("sends a stay as a tenant only of a sale whose owner uses it", () => {
    expect(createListingBody({ ...sale, terms: owner })).toMatchObject(owner);
    const vacant = { ...owner, occupancy: { kind: "vacant" } } as const;
    expect(createListingBody({ ...sale, terms: vacant })).not.toHaveProperty("leaseback");
    const lease = { ...sale, deal_type: "lease", terms: owner } as const;
    expect(createListingBody(lease)).not.toHaveProperty("leaseback");
  });

  it("sends a day to move in only with its day", () => {
    const some = { ...sale, terms: { move_in_type: "date_specified" } } as const;
    expect(createListingBody(some)).not.toHaveProperty("move_in_type");
  });

  it("takes off an edited listing what was emptied, and keeps what was not touched", () => {
    const terms = {
      occupancy: { kind: "tenant_occupied", ends_on: "2099-01-02" },
      move_in_type: "immediate",
      available_from: "2020-01-02",
      management_fee_krw: 0,
    } as const;
    const listing = { ...createListingBody({ ...sale, terms }), tags: ["합성"] } as Listing;
    const values = said(listing);
    expect(values.terms).toEqual(terms);
    expect(editListingBody(listing, values)).toMatchObject({ ...terms, tags: ["합성"] });
    const emptied = editListingBody(listing, { ...values, terms: { move_in_type: "immediate" } });
    expect(emptied).toMatchObject({ move_in_type: "immediate", tags: ["합성"] });
    for (const field of ["occupancy", "available_from", "management_fee_krw"]) {
      expect(emptied).not.toHaveProperty(field);
    }
  });

  it("says a day gone by as now", () => {
    expect(movesOn({ move_in_type: "immediate", available_from: "2020-01-02" })).toBe("now");
    expect(movesOn({ move_in_type: "date_specified", available_from: "2099-01-02" })).toBe(
      "2099-01-02",
    );
    expect(movesOn({ move_in_negotiable: true })).toBeNull();
  });
});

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
      advertises: "office",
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
