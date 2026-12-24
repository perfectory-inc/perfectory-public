/**
 * The listing form: a member's new draft on the platform listing service, in the listing contract's fields
 * (platforms/foundation-platform/config/listing.contract.json, typed from its OpenAPI document).
 *
 * The platform is the judge: this schema only gives quick feedback, and the server may still refuse. Official facts
 * (area, land category, address, the land that goes with a building) are not asked: the listing names what it offers
 * on each parcel and the places join them.
 */

import { z } from "zod";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import type { Asset, AssetType } from "@/lib/listings/asset-fields";
import type { Listing } from "@/lib/listings/platform";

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

const AMOUNTS = ["sale_price_krw", "deposit_krw", "monthly_rent_krw"] as const;

export const OFFERS = ["building", "land", "unit"] as const satisfies readonly AssetType[];

/** What a listing offers on one parcel. `assets` is null until the parcel's buildings are read from the register. */
export interface Place {
  readonly pnu: string;
  readonly offers: AssetType;
  readonly assets: readonly Asset[] | null;
}

/** An asset as the form first writes it; its order and whether it is the main one are the listing's to say. */
export function newAsset(asset_type: AssetType, pnu: string, registerKey?: string): Asset {
  return {
    asset_type,
    is_primary: false,
    order_number: 0,
    pnu,
    ...(registerKey ? { building_register_key: registerKey } : {}),
  };
}

/** `pnu` offered as `offers`: a building's own are not known until its register answers. */
export function newPlace(pnu: string, offers: AssetType): Place {
  return { pnu, offers, assets: offers === "building" ? null : [newAsset(offers, pnu)] };
}

/** The places once the category went `from` one `to` another: land offers its parcels' land, a factory its buildings. */
export function placesFor(from: string, to: string, places: readonly Place[]): Place[] {
  const land = to === "land";
  return places.map((place) =>
    (from === "land") === land || (place.offers === "land") === land
      ? place
      : newPlace(place.pnu, land ? "land" : "building"),
  );
}

// A message is an i18n key (listingForm.errors.*); the form translates it where it shows it.
const amount = z.number().int().positive("listingForm.errors.amountMin").nullable();

export const createListingSchema = z
  .object({
    /** What it offers and where, the main one first. */
    places: z
      .array(
        z.object({
          pnu: z.string().regex(PNU_PATTERN),
          offers: z.enum(OFFERS),
          assets: z.custom<Place["assets"]>(),
        }),
      )
      .min(1, "listingForm.errors.parcelRequired")
      .refine(
        (places) => places.every(({ assets }) => assets),
        "listingForm.errors.buildingsUnread",
      )
      .refine(
        (places) => places.every(({ assets }) => assets?.length !== 0),
        "listingForm.errors.nothingOffered",
      ),
    category: z.enum(CATEGORIES, { error: "listingForm.errors.required" }),
    deal_type: z.enum(DEAL_TYPES, { error: "listingForm.errors.required" }),
    visibility: z.enum(VISIBILITIES, { error: "listingForm.errors.required" }),
    sale_price_krw: amount,
    deposit_krw: amount,
    monthly_rent_krw: amount,
    price_negotiable: z.boolean(),
    description: z.string(),
  })
  .superRefine((values, ctx) => {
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
  });

export type CreateListingFormValues = z.infer<typeof createListingSchema>;

/** The places' assets in the listing's order, the first the main one. */
function assetsOf(places: readonly Place[]): Asset[] {
  return places
    .flatMap(({ pnu, assets }) => (assets ?? []).map((asset) => ({ ...asset, pnu })))
    .map((asset, order_number) => ({ ...asset, is_primary: order_number === 0, order_number }));
}

/** The body of `POST /v1/listings`: the form's values as the contract's fields. */
export function createListingBody(values: CreateListingFormValues): Record<string, unknown> {
  const named: readonly string[] = DEAL_AMOUNTS[values.deal_type];
  const amounts = Object.fromEntries(
    AMOUNTS.filter((field) => named.includes(field)).map((field) => [field, values[field]]),
  );
  const text = values.description.trim();
  const assets = assetsOf(values.places);
  return {
    category: values.category,
    asset_type: assets[0]?.asset_type,
    listing_source: "member",
    deal_type: values.deal_type,
    visibility: values.visibility,
    ...amounts,
    price_negotiable: values.price_negotiable,
    primary_pnu: assets[0]?.pnu,
    // The description is a ProseMirror document: one paragraph of the text, or an empty document.
    description: {
      type: "doc",
      content: text ? [{ type: "paragraph", content: [{ type: "text", text }] }] : [],
    },
    assets,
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

/** A listing's assets by the parcel they stand on, the main asset's first. */
function placesOf(listing: Listing): Place[] {
  const ordered = [...listing.assets].sort(
    (a, b) => Number(b.is_primary) - Number(a.is_primary) || a.order_number - b.order_number,
  );
  const byParcel = new Map<string, Asset[]>();
  for (const asset of ordered) {
    const pnu = asset.pnu ?? listing.primary_pnu;
    if (pnu) byParcel.set(pnu, [...(byParcel.get(pnu) ?? []), asset]);
  }
  return [...byParcel].map(([pnu, assets]) => ({
    pnu,
    offers:
      (["building", "unit"] as const).find((type) =>
        assets.some(({ asset_type }) => asset_type === type),
      ) ?? "land",
    assets,
  }));
}

/** A listing's fields as the form's values, for its edit. */
export function listingFormValues(listing: Listing): CreateListingFormValues {
  return {
    places: placesOf(listing),
    category: listing.category as CreateListingFormValues["category"],
    deal_type: listing.deal_type,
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
 * the form edits and the photos in their order. What the form cannot show stays: the source, the assets as they were
 * when none was changed, and a formatted description whose text was not changed.
 */
export function editListingBody(
  listing: Listing,
  values: CreateListingFormValues,
  photos: readonly string[],
): Record<string, unknown> {
  const edited = createListingBody(values);
  const body: Record<string, unknown> = {
    ...listing,
    ...edited,
    listing_source: listing.listing_source,
    photos,
  };
  for (const field of AMOUNTS) {
    if (!(field in edited)) delete body[field];
  }
  const before = listingFormValues(listing);
  if (JSON.stringify(values.places) === JSON.stringify(before.places)) {
    body.asset_type = listing.asset_type;
    body.primary_pnu = listing.primary_pnu;
    body.assets = listing.assets;
  }
  if (values.description.trim() === documentText(listing.description).trim()) {
    body.description = listing.description;
  }
  return body;
}

/** What the platform answers a create with: the new draft, named by its listing id. */
export const CreateListingResponseSchema = z.object({
  listing_id: z.string().uuid(),
  version: z.number().int().positive(),
});

export type CreateListingResponse = z.infer<typeof CreateListingResponseSchema>;
