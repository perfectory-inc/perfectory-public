/**
 * What a member says of a listing, and the body the platform's listing service takes
 * (platforms/foundation-platform/config/listing.contract.json, typed from its OpenAPI document). Official facts
 * (area, land category, address, a unit's floor and area) are not asked: the listing names its parcels and what it offers
 * of the buildings on them, and the reader joins them.
 */

import type { ListingFields } from "@perfectory/platform/listing";
import type { Utilities } from "@/lib/listings/facilities";
import type { Space as ListedSpace, Listing } from "@/lib/listings/platform";
import { TERMS, type Terms, termsOf } from "@/lib/listings/terms";

export const CATEGORIES = ["factory", "warehouse", "land"] as const satisfies readonly NonNullable<
  Listing["category"]
>[];

export const DEAL_TYPES = ["sale", "lease"] as const satisfies readonly Listing["deal_type"][];

/** Who sees the listing once published: anyone, verified businesses, or none but its holders. */
export const VISIBILITIES = [
  "public",
  "verified_business",
  "private",
] as const satisfies readonly Listing["visibility"][];

/** The amounts each deal names (the contract's `allOf`: a sale its price, a lease its deposit and rent). */
export const DEAL_AMOUNTS = {
  sale: ["sale_price_krw"],
  lease: ["deposit_krw", "monthly_rent_krw"],
} as const satisfies Record<(typeof DEAL_TYPES)[number], readonly (keyof Listing)[]>;

export type Scope = NonNullable<Listing["scope"]>;

/** What may be offered of a factory or a warehouse, by the deal: a lease has no land to leave out. */
export const SCOPES = {
  sale: ["all", "building_only", "part"],
  lease: ["all", "part"],
} as const satisfies Record<(typeof DEAL_TYPES)[number], readonly Scope[]>;

/** A building, a part of one or a unit offered. `unsaid`: a part of which nothing is said yet; it is never sent. */
export type Space = ListedSpace & { readonly unsaid?: true };

/** What a listing offers on one parcel. `spaces` is null until the parcel's buildings are read from the register. */
export interface Place {
  readonly pnu: string;
  readonly utilities: Utilities;
  readonly spaces: readonly Space[] | null;
  /** What was written of it before another answer took it off: it comes back with the building or the unit. */
  readonly before?: readonly Space[];
  /** What the search called it, for one whose own record cannot be read. */
  readonly label?: string;
}

const sameSpace = (a: Space, b: Space) =>
  a.unit_id === b.unit_id && a.building_register_key === b.building_register_key;

/** What was ever written at `place`, the last of each building and unit. */
export const writtenAt = ({ spaces, before = [] }: Place): readonly Space[] => [
  ...(spaces ?? []),
  ...before.filter((space) => !spaces?.some((now) => sameSpace(now, space))),
];

/** `place` offering `spaces`; what it offered before is kept beside. */
export const withSpaces = (place: Place, spaces: readonly Space[] | null): Place => ({
  ...place,
  spaces,
  before: writtenAt(place),
});

/** `pnu` as land, or as what stands on it, which is not known until its register answers. */
export function newPlace(pnu: string, land: boolean): Place {
  return { pnu, utilities: {}, spaces: land ? [] : null };
}

export const isUnit = ({ unit_id }: Space) => unit_id !== undefined;

/** Whether it is a part of a building the register does not divide: some floors, an area or a number. */
export const isPart = (space: Space) =>
  !isUnit(space) &&
  [space.unsaid, space.floors, space.area_m2, space.name].some((said) => said !== undefined);

/** The building of `key` at `pnu`, whole; what `was` written of it stays. */
export function wholeBuilding(pnu: string, key: string | undefined, was: readonly Space[]): Space {
  const before = was.find((space) => !isUnit(space) && space.building_register_key === key);
  const {
    floors: _floors,
    area_m2: _area,
    name: _name,
    unsaid: _unsaid,
    ...whole
  } = before ?? { pnu, ...(key && { building_register_key: key }) };
  return whole;
}

/**
 * What `scope` offers at `pnu` before anything is picked: its buildings by these register numbers (one unnamed where
 * the register has none), or of a part what is left to pick. What `was` written of the same buildings stays.
 */
export function offeredAt(
  pnu: string,
  scope: Scope | "unsaid",
  registered: { readonly keys: readonly string[]; readonly divided: boolean },
  was: readonly Space[] = [],
): Space[] {
  const { keys, divided } = registered;
  if (scope === "part") {
    return divided || keys.length > 1
      ? []
      : [{ ...wholeBuilding(pnu, keys[0], was), unsaid: true }];
  }
  return (keys.length > 0 ? keys : [undefined]).map((key) => wholeBuilding(pnu, key, was));
}

/** Whether something is still to be picked or said of a part offered at `place`. */
export const unpicked = ({ spaces }: Place) =>
  spaces?.length === 0 || !!spaces?.some(({ unsaid }) => unsaid);

/** The places once the category went `from` one `to` another: land offers its parcels, a factory what stands on them. */
function placesFor(from: string | null, to: string, places: readonly Place[]): readonly Place[] {
  const land = to === "land";
  return (from === "land") === land
    ? places
    : places.map((place) => withSpaces(place, land ? [] : null));
}

const AMOUNTS = ["sale_price_krw", "deposit_krw", "monthly_rent_krw"] as const;

/** A photo the store has, and what the browser shows of it. */
export interface Photo {
  readonly key: string;
  readonly src: string;
}

/** What a member says of a listing, in the contract's fields; `null` is not said yet. */
export interface Answers {
  readonly category: (typeof CATEGORIES)[number] | null;
  readonly deal_type: (typeof DEAL_TYPES)[number] | null;
  /** What it offers and where, the main one first. */
  readonly places: readonly Place[];
  /** What is offered of a factory or a warehouse; "unsaid" of an imported listing never asked. */
  readonly scope: Scope | "unsaid" | null;
  /** The parcels a building offered also stands on that the seller keeps, by place. */
  readonly kept: readonly string[];
  readonly sale_price_krw: number | null;
  readonly deposit_krw: number | null;
  readonly monthly_rent_krw: number | null;
  readonly price_negotiable: boolean;
  readonly terms: Terms;
  readonly photos: readonly Photo[];
  readonly description: string;
  readonly visibility: (typeof VISIBILITIES)[number];
  /**
   * Who must say what an office's advertisement says (the contract's `advertised`): the office listing it, or its owner
   * about to hand it to one. Never sent.
   */
  readonly advertises: "office" | "owner" | null;
}

/** Answers that say what kind of listing it is: enough to write its body. */
export type SaidAnswers = Answers & {
  readonly category: NonNullable<Answers["category"]>;
  readonly deal_type: NonNullable<Answers["deal_type"]>;
};

/** `answers` of another category. Between land and buildings the question of what is offered is another: asked anew. */
export function ofCategory(answers: Answers, category: SaidAnswers["category"]): Answers {
  const same = (answers.category === "land") === (category === "land");
  return {
    ...answers,
    category,
    places: placesFor(answers.category, category, answers.places),
    scope: same || answers.scope === "unsaid" ? answers.scope : null,
  };
}

/** `answers` of another deal: "all of it" is another thing of a sale and of a lease. */
export function ofDeal(answers: Answers, deal_type: SaidAnswers["deal_type"]): Answers {
  const { deal_type: before, scope } = answers;
  const stays = before === deal_type || scope === "part" || scope === "unsaid";
  return { ...answers, deal_type, scope: stays ? scope : null };
}

/** `answers` offering `scope`: what that is at each address is the register's to say. */
export function ofScope(answers: Answers, scope: Scope): Answers {
  if (answers.scope === scope) return answers;
  return { ...answers, scope, places: answers.places.map((place) => withSpaces(place, null)) };
}

/**
 * What is offered of the places' buildings. An address without a building, beside one with buildings, is land that goes
 * with them: no building is written of it.
 */
function spacesOf({ places, category, scope }: Answers): ListedSpace[] {
  if (category === "land") return [];
  const landToo =
    (scope === "all" || scope === "unsaid") &&
    places.some(({ spaces }) => spaces?.some((space) => space.building_register_key));
  const bare = (space: Space) => Object.keys(space).every((name) => name === "pnu");
  return places
    .flatMap(({ spaces }) => spaces ?? [])
    .filter((space) => !(landToo && bare(space)))
    .map(({ unsaid: _unsaid, ...space }) => space);
}

/** Whether a parcel can be kept: only of an answer the land goes with, and land itself is offered parcel by parcel. */
export const keepsLand = ({ category, scope }: Pick<Answers, "category" | "scope">): boolean =>
  category !== "land" && scope !== "building_only" && scope !== "part";

/** The body of `POST /v1/listings`: the answers as the contract's fields. */
export function createListingBody(values: SaidAnswers): ListingFields {
  const named: readonly string[] = DEAL_AMOUNTS[values.deal_type];
  const amounts = Object.fromEntries(
    AMOUNTS.filter((field) => named.includes(field)).map((field) => [field, values[field]]),
  );
  const text = values.description.trim();
  const scope = values.category === "land" ? (values.scope ?? "all") : values.scope;
  return {
    category: values.category,
    deal_type: values.deal_type,
    visibility: values.visibility,
    ...amounts,
    price_negotiable: values.price_negotiable,
    ...termsOf(values),
    // The description is a ProseMirror document: one paragraph of the text, or an empty document.
    description: {
      type: "doc",
      content: text ? [{ type: "paragraph", content: [{ type: "text", text }] }] : [],
    },
    ...(scope && scope !== "unsaid" && { scope }),
    ...(keepsLand(values) && values.kept.length > 0
      ? { excluded_place_ids: [...values.kept] }
      : {}),
    // The first is the listing's address and its point on the map.
    parcels: values.places.map(({ pnu, utilities }) => ({ pnu, ...utilities })),
    spaces: spacesOf(values),
    ...(values.photos.length > 0 && { photos: values.photos.map(({ key }) => key) }),
  };
}

/** The text of a ProseMirror document, its paragraphs on their own lines: what a member edits. */
function documentText(document: unknown): string {
  const blocks = (document as { content?: { content?: { text?: string }[] }[] } | undefined)
    ?.content;
  return (blocks ?? [])
    .map((block) => (block.content ?? []).map((inline) => inline.text ?? "").join(""))
    .join("\n");
}

/** What a listing offers by the parcel it is on. */
function placesOf({ parcels, spaces }: Listing): Place[] {
  return parcels.map(
    ({ pnu, place_id: _place, place_unresolved_reason: _reason, ...utilities }) => ({
      pnu,
      utilities,
      spaces: spaces.filter((space) => space.pnu === pnu),
    }),
  );
}

/** A listing's fields as answers, for its edit. `photos` are its photos with their signed addresses. */
export function answersOf(listing: Listing, photos: readonly Photo[] = []): Answers {
  return {
    photos,
    places: placesOf(listing),
    category: listing.category ?? null,
    deal_type: listing.deal_type,
    scope: listing.scope ?? "unsaid",
    kept: listing.excluded_place_ids ?? [],
    visibility: listing.visibility,
    advertises: listing.transaction_method === "brokerage" ? "office" : null,
    sale_price_krw: listing.sale_price_krw ?? null,
    deposit_krw: listing.deposit_krw ?? null,
    monthly_rent_krw: listing.monthly_rent_krw ?? null,
    price_negotiable: listing.price_negotiable ?? false,
    terms: Object.fromEntries(
      TERMS.filter((field) => listing[field] !== undefined).map((field) => [field, listing[field]]),
    ),
    description: documentText(listing.description),
  };
}

/** What the places offer, without what the screen alone keeps of them. */
const offeredOf = ({ places }: Answers) =>
  places.map(({ pnu, utilities, spaces }) => ({ pnu, utilities, spaces }));

/**
 * The body of an edit (`PUT /v1/listings/{id}`), which replaces the listing's fields: the listing as it is, with what
 * was answered. What the screen cannot show stays: the lines as they were when none was
 * changed, and a formatted description whose text was not changed.
 */
export function editListingBody(listing: Listing, values: SaidAnswers): ListingFields {
  const edited = createListingBody(values);
  const body: Record<string, unknown> = {
    ...listing,
    ...edited,
    photos: values.photos.map(({ key }) => key),
  };
  const ofSales = values.deal_type === "sale" ? [] : ["whole_company"];
  for (const field of [...AMOUNTS, ...TERMS, "excluded_place_ids", ...ofSales]) {
    if (!(field in edited)) delete body[field];
  }
  const before = answersOf(listing);
  if (JSON.stringify(offeredOf(values)) === JSON.stringify(offeredOf(before))) {
    body.parcels = listing.parcels;
    body.spaces = listing.spaces;
  }
  if (values.description.trim() === documentText(listing.description).trim()) {
    body.description = listing.description;
  }
  return body as ListingFields;
}
