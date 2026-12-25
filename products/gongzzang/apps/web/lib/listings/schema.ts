/**
 * The listing form: a member's new draft on the platform listing service, in the listing contract's fields
 * (platforms/foundation-platform/config/listing.contract.json, typed from its OpenAPI document).
 *
 * The platform is the judge: this schema only gives quick feedback, and the server may still refuse. Official facts
 * (area, land category, address, a unit's floor and area) are not asked: the listing names its parcels and what it offers
 * of the buildings on them, and the reader joins them.
 */

import type { ListingFields } from "@perfectory/platform/listing";
import { z } from "zod";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import type { Utilities } from "@/lib/listings/facilities";
import type { Space as ListedSpace, Listing } from "@/lib/listings/platform";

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

const AMOUNTS = ["sale_price_krw", "deposit_krw", "monthly_rent_krw"] as const;

/** A building, a part of one or a unit offered. `unsaid`: a part of which nothing is said yet; it is never sent. */
export type Space = ListedSpace & { readonly unsaid?: true };

/** What a listing offers on one parcel. `spaces` is null until the parcel's buildings are read from the register. */
export interface Place {
  readonly pnu: string;
  readonly utilities: Utilities;
  readonly spaces: readonly Space[] | null;
}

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
export function placesFor(from: string, to: string, places: readonly Place[]): Place[] {
  const land = to === "land";
  return (from === "land") === land
    ? [...places]
    : places.map((place) => ({ ...place, spaces: land ? [] : null }));
}

// A message is an i18n key (listingForm.errors.*); the form translates it where it shows it.
const price = z.number().int().positive("listingForm.errors.amountMin").nullable();
/** 0 is an answer: a lease of only a deposit (전세) or of only a rent. */
const leaseAmount = z.number().int().nonnegative().nullable();

export const createListingSchema = z
  .object({
    /** What it offers and where, the main one first. */
    places: z
      .array(
        z.object({
          pnu: z.string().regex(PNU_PATTERN),
          utilities: z.custom<Place["utilities"]>(),
          spaces: z.custom<Place["spaces"]>(),
        }),
      )
      .min(1, "listingForm.errors.parcelRequired"),
    category: z.enum(CATEGORIES, { error: "listingForm.errors.required" }),
    deal_type: z.enum(DEAL_TYPES, { error: "listingForm.errors.required" }),
    /** What is offered of a factory or a warehouse: `null` until answered, "unsaid" of an imported listing never asked. */
    scope: z.enum([...SCOPES.sale, "unsaid"]).nullable(),
    /** The parcels a building offered also stands on that the seller keeps, by place. */
    kept: z.array(z.string()),
    visibility: z.enum(VISIBILITIES, { error: "listingForm.errors.required" }),
    sale_price_krw: price,
    deposit_krw: leaseAmount,
    monthly_rent_krw: leaseAmount,
    price_negotiable: z.boolean(),
    description: z.string(),
  })
  .superRefine((values, ctx) => {
    if (values.category !== "land") {
      if (values.scope === null) {
        ctx.addIssue({ code: "custom", path: ["scope"], message: "listingForm.errors.required" });
      } else if (
        values.places.some(
          (place) => place.spaces === null || (values.scope === "part" && unpicked(place)),
        )
      ) {
        // Each address says which it is: its buildings unread, or nothing picked of them.
        ctx.addIssue({ code: "custom", path: ["places"], message: "listingForm.errors.required" });
      }
    }
    const named: readonly string[] = DEAL_AMOUNTS[values.deal_type];
    for (const field of AMOUNTS) {
      if (named.includes(field) && values[field] === null) {
        ctx.addIssue({
          code: "custom",
          path: [field],
          message: "listingForm.errors.amountRequired",
        });
      }
    }
    if (values.deal_type === "lease" && values.deposit_krw === 0 && values.monthly_rent_krw === 0) {
      ctx.addIssue({
        code: "custom",
        path: ["deposit_krw"],
        message: "listingForm.errors.leaseFree",
      });
    }
  });

export type CreateListingFormValues = z.infer<typeof createListingSchema>;

/**
 * What is offered of the places' buildings. An address without a building, beside one with buildings, is land that goes
 * with them: no building is written of it.
 */
function spacesOf({ places, category, scope }: CreateListingFormValues): ListedSpace[] {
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
export const keepsLand = ({
  category,
  scope,
}: Pick<CreateListingFormValues, "category" | "scope">): boolean =>
  category !== "land" && scope !== "building_only" && scope !== "part";

/** The body of `POST /v1/listings`: the form's values as the contract's fields. */
export function createListingBody(values: CreateListingFormValues): ListingFields {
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
    // The description is a ProseMirror document: one paragraph of the text, or an empty document.
    description: {
      type: "doc",
      content: text ? [{ type: "paragraph", content: [{ type: "text", text }] }] : [],
    },
    ...(scope && scope !== "unsaid" && { scope }),
    ...(keepsLand(values) && values.kept.length > 0 ? { excluded_place_ids: values.kept } : {}),
    // The first is the listing's address and its point on the map.
    parcels: values.places.map(({ pnu, utilities }) => ({ pnu, ...utilities })),
    spaces: spacesOf(values),
  };
}

/** The text of a ProseMirror document, its paragraphs on their own lines: what the form's textarea edits. */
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

/** A listing's fields as the form's values, for its edit. */
export function listingFormValues(listing: Listing): CreateListingFormValues {
  return {
    places: placesOf(listing),
    category: listing.category as CreateListingFormValues["category"],
    deal_type: listing.deal_type,
    scope: listing.scope ?? "unsaid",
    kept: listing.excluded_place_ids ?? [],
    visibility: listing.visibility,
    sale_price_krw: listing.sale_price_krw ?? null,
    deposit_krw: listing.deposit_krw ?? null,
    monthly_rent_krw: listing.monthly_rent_krw ?? null,
    price_negotiable: listing.price_negotiable ?? false,
    description: documentText(listing.description),
  };
}

/**
 * The body of an edit (`PUT /v1/listings/{id}`), which replaces the listing's fields: the listing as it is, with what
 * the form edits and the photos in their order. What the form cannot show stays: the lines as they were when none was
 * changed, and a formatted description whose text was not changed.
 */
export function editListingBody(
  listing: Listing,
  values: CreateListingFormValues,
  photos: readonly string[],
): ListingFields {
  const edited = createListingBody(values);
  const body: Record<string, unknown> = { ...listing, ...edited, photos };
  const ofSales = values.deal_type === "sale" ? [] : ["leaseback", "whole_company"];
  for (const field of [...AMOUNTS, "excluded_place_ids", ...ofSales]) {
    if (!(field in edited)) delete body[field];
  }
  const before = listingFormValues(listing);
  if (JSON.stringify(values.places) === JSON.stringify(before.places)) {
    body.parcels = listing.parcels;
    body.spaces = listing.spaces;
  }
  if (values.description.trim() === documentText(listing.description).trim()) {
    body.description = listing.description;
  }
  return body as ListingFields;
}
