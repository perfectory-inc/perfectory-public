/**
 * The listing form: a member's new draft on the platform listing service, in the listing contract's fields
 * (platforms/foundation-platform/config/listing.contract.json, typed from its OpenAPI document).
 *
 * The platform is the judge: this schema only gives quick feedback, and the server may still refuse. Official facts
 * (area, land category, address) are not asked: the listing names its parcels and the places join them.
 */

import { z } from "zod";
import { PNU_PATTERN } from "@/lib/identity/patterns";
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

// A message is an i18n key (listingForm.errors.*); the form translates it where it shows it.
const amount = z.number().int().positive("listingForm.errors.amountMin").nullable();

export const createListingSchema = z
  .object({
    /** The parcels it stands on, the main one first. */
    pnus: z.array(z.string().regex(PNU_PATTERN)).min(1, "listingForm.errors.parcelRequired"),
    category: z.enum(CATEGORIES, { error: "listingForm.errors.required" }),
    /** One unit of a building is offered, not the building. */
    unit_only: z.boolean(),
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

type Asset = Listing["assets"][number];

/** What the listing mainly offers, which the member is not asked in the contract's words. */
function primaryType({ category, unit_only }: CreateListingFormValues): Listing["asset_type"] {
  if (category === "land") return "land";
  return unit_only ? "unit" : "building";
}

/**
 * The assets of a listing offering `type` on `pnus`: the main one on the first parcel, the land of each other. What
 * `held` (the assets it had, of the same type) says of a parcel still chosen stays.
 */
function assetsOf(
  type: Listing["asset_type"],
  pnus: readonly string[],
  held: readonly Asset[] = [],
): Asset[] {
  const primary = held.find(({ is_primary, pnu }) => is_primary && pnu === pnus[0]) ??
    held.find(({ asset_type, pnu }) => asset_type === type && pnu === pnus[0]) ?? {
      asset_type: type,
      is_primary: true,
      order_number: 0,
      pnu: pnus[0],
    };
  const kept = held.filter(
    (asset) => asset !== primary && !asset.is_primary && (!asset.pnu || pnus.includes(asset.pnu)),
  );
  const added = pnus
    .slice(1)
    .filter((pnu) => !kept.some((asset) => asset.pnu === pnu))
    .map((pnu): Asset => ({ asset_type: "land", is_primary: false, order_number: 0, pnu }));
  return [primary, ...kept, ...added].map((asset, order_number) => ({
    ...asset,
    is_primary: order_number === 0,
    order_number,
  }));
}

/** The body of `POST /v1/listings`: the form's values as the contract's fields. */
export function createListingBody(values: CreateListingFormValues): Record<string, unknown> {
  const named: readonly string[] = DEAL_AMOUNTS[values.deal_type];
  const amounts = Object.fromEntries(
    AMOUNTS.filter((field) => named.includes(field)).map((field) => [field, values[field]]),
  );
  const text = values.description.trim();
  const type = primaryType(values);
  return {
    category: values.category,
    asset_type: type,
    listing_source: "member",
    deal_type: values.deal_type,
    visibility: values.visibility,
    ...amounts,
    price_negotiable: values.price_negotiable,
    primary_pnu: values.pnus[0],
    // The description is a ProseMirror document: one paragraph of the text, or an empty document.
    description: {
      type: "doc",
      content: text ? [{ type: "paragraph", content: [{ type: "text", text }] }] : [],
    },
    assets: assetsOf(type, values.pnus),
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

/** A listing's fields as the form's values, for its edit. */
export function listingFormValues(listing: Listing): CreateListingFormValues {
  const pnus = [listing.primary_pnu, ...listing.assets.map(({ pnu }) => pnu)];
  return {
    pnus: [...new Set(pnus.filter((pnu) => pnu != null))],
    category: listing.category as CreateListingFormValues["category"],
    unit_only: listing.asset_type === "unit",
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
 * the form edits and the photos in their order. What the form cannot show stays: the source, the primary asset's type
 * while the category is the same (a factory listed by its land), the assets of the parcels still chosen, and a
 * formatted description whose text was not changed.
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
  if (values.category === before.category && values.unit_only === before.unit_only) {
    body.asset_type = listing.asset_type;
    body.assets =
      values.pnus.join() === before.pnus.join()
        ? listing.assets
        : assetsOf(
            listing.asset_type,
            values.pnus,
            listing.assets.map((asset) =>
              asset.is_primary && !asset.pnu ? { ...asset, pnu: listing.primary_pnu } : asset,
            ),
          );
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
