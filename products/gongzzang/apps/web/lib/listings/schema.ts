/**
 * The listing form: a member's new draft on the platform listing service, in the listing contract's fields
 * (platforms/foundation-platform/config/listing.contract.json, typed from its OpenAPI document).
 *
 * The platform is the judge: this schema only gives quick feedback, and the server may still refuse. Official facts
 * (area, land category, address) are not asked: the listing names its parcel and the place joins them.
 */

import { z } from "zod";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import type { Listing } from "@/lib/listings/platform";

export const CATEGORIES = ["factory", "warehouse", "land"] as const satisfies readonly NonNullable<
  Listing["category"]
>[];

export const ASSET_TYPES = [
  "building",
  "land",
  "unit",
] as const satisfies readonly Listing["asset_type"][];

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
    pnu: z.string().regex(PNU_PATTERN, "listingForm.errors.pnuFormat"),
    category: z.enum(CATEGORIES, { error: "listingForm.errors.required" }),
    asset_type: z.enum(ASSET_TYPES, { error: "listingForm.errors.required" }),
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

/** The body of `POST /v1/listings`: the form's values as the contract's fields, the one asset its parcel. */
export function createListingBody(values: CreateListingFormValues): Record<string, unknown> {
  const named: readonly string[] = DEAL_AMOUNTS[values.deal_type];
  const amounts = Object.fromEntries(
    AMOUNTS.filter((field) => named.includes(field)).map((field) => [field, values[field]]),
  );
  const text = values.description.trim();
  return {
    category: values.category,
    asset_type: values.asset_type,
    listing_source: "member",
    deal_type: values.deal_type,
    visibility: values.visibility,
    ...amounts,
    price_negotiable: values.price_negotiable,
    primary_pnu: values.pnu,
    // The description is a ProseMirror document: one paragraph of the text, or an empty document.
    description: {
      type: "doc",
      content: text ? [{ type: "paragraph", content: [{ type: "text", text }] }] : [],
    },
    assets: [{ asset_type: values.asset_type, is_primary: true, order_number: 0, pnu: values.pnu }],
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
  return {
    pnu: listing.primary_pnu ?? "",
    category: listing.category as CreateListingFormValues["category"],
    asset_type: listing.asset_type,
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
 * the form edits and the photos in their order. What the form cannot show stays: the source, the assets
 * while the parcel and type are the same, and a formatted description whose text was not changed.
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
  if (values.pnu === listing.primary_pnu && values.asset_type === listing.asset_type) {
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
