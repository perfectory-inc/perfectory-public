/**
 * The listing form: a member's new draft on the platform listing service, in the listing contract's fields
 * (platforms/foundation-platform/config/listing.contract.json, typed from its OpenAPI document).
 *
 * The platform is the judge: this schema only gives quick feedback, and the server may still refuse. Official facts
 * (area, land category, address, a unit's floor and area) are not asked: the listing names the units, buildings or land
 * it offers on each parcel and the reader joins them.
 */

import { z } from "zod";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import { type Asset, type AssetType, optionsOf } from "@/lib/listings/asset-fields";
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

export type Scope = NonNullable<Listing["scope"]>;

/** What may be offered of a factory or a warehouse, by the deal: a lease has no land to leave out. */
export const SCOPES = {
  sale: ["all", "building_only", "part"],
  lease: ["all", "part"],
} as const satisfies Record<(typeof DEAL_TYPES)[number], readonly Scope[]>;

const AMOUNTS = ["sale_price_krw", "deposit_krw", "monthly_rent_krw"] as const;

/** What a listing offers on one parcel. `assets` is null until the parcel's buildings are read from the register. */
export interface Place {
  readonly pnu: string;
  readonly assets: readonly Asset[] | null;
}

/** An asset as the form first writes it; its order and whether it is the main one are the listing's to say. */
export function newAsset(
  asset_type: AssetType,
  pnu: string,
  named: Pick<Asset, "building_register_key" | "unit_id"> = {},
): Asset {
  return { asset_type, is_primary: false, order_number: 0, pnu, ...named };
}

/** `pnu` as land, or as what stands on it, which is not known until its register answers. */
export function newPlace(pnu: string, land: boolean): Place {
  return { pnu, assets: land ? [newAsset("land", pnu)] : null };
}

export const isBuilding = ({ asset_type }: Asset) => asset_type === "building";
export const isLand = ({ asset_type }: Asset) => asset_type === "land";
export const isUnit = ({ asset_type }: Asset) => asset_type === "unit";

/**
 * What a listing offers, as its seller answered. One imported from before the question has no answer; a sale that
 * lists the land at every parcel its buildings stand on says the land goes too. Undefined: it does not say.
 * shortcut: read from the `assets` lines, delete once listings are moved to `parcels` and `spaces` with this written.
 */
export function scopeOf(listing: Listing): Scope | undefined {
  const { scope, category, deal_type, primary_pnu } = listing;
  if (scope || category === "land" || deal_type !== "sale") return scope ?? undefined;
  const assets = listing.assets ?? [];
  const land = new Set(assets.filter(isLand).map(({ pnu }) => pnu ?? primary_pnu));
  const others = assets.filter((asset) => !isLand(asset));
  const whole = others.every((asset) => isBuilding(asset) && !asset.part);
  return others.length > 0 && whole && others.every(({ pnu }) => land.has(pnu ?? primary_pnu))
    ? "all"
    : undefined;
}

/**
 * What `scope` offers at `pnu` before anything is picked: its buildings by these register numbers (one unnamed where
 * the register has none), or of a part what is left to pick, `part: {}` being one nothing is said of yet.
 * What `was` written of the same buildings and land stays.
 */
export function offeredAt(
  pnu: string,
  scope: Scope | "unsaid",
  registered: { readonly keys: readonly string[]; readonly divided: boolean },
  was: readonly Asset[] = [],
): Asset[] {
  const { keys, divided } = registered;
  const building = (key?: string): Asset => {
    const { part: _before, ...whole } =
      was.find(
        (asset) => isBuilding(asset) && (asset.building_register_key ?? undefined) === key,
      ) ?? newAsset("building", pnu, key ? { building_register_key: key } : {});
    return whole;
  };
  if (scope === "part") {
    return divided || keys.length > 1 ? [] : [{ ...building(keys[0]), part: {} }];
  }
  const land = scope === "building_only" ? undefined : was.find(isLand);
  if (keys.length === 0) return [land ?? building()];
  return [...keys.map(building), ...(land && written(land) ? [land] : [])];
}

const written = (asset: Asset) => Object.keys(optionsOf(asset)).length > 0;

/** Whether a part is offered of which nothing is said: no floor, no area and no number. */
export const partUnsaid = ({ part }: Asset) => part !== undefined && Object.keys(part).length === 0;

/** Whether something is still to be picked or said of a part offered at `place`. */
export const unpicked = ({ assets }: Place) => assets?.length === 0 || !!assets?.some(partUnsaid);

/** The places once the category went `from` one `to` another: land offers its parcels, a factory what stands on them. */
export function placesFor(from: string, to: string, places: readonly Place[]): Place[] {
  const land = to === "land";
  return (from === "land") === land ? [...places] : places.map(({ pnu }) => newPlace(pnu, land));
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
          assets: z.custom<Place["assets"]>(),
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
      } else if (values.places.some((place) => place.assets === null || unpicked(place))) {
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
 * The places' assets in the listing's order, the first the main one. An address without a building, beside one with
 * buildings, is land that goes with them.
 */
function assetsOf({ places, scope }: CreateListingFormValues): Asset[] {
  const landToo =
    (scope === "all" || scope === "unsaid") &&
    places.some(({ assets }) => assets?.some((asset) => asset.building_register_key));
  return places
    .flatMap(({ pnu, assets }) =>
      (assets ?? []).map((asset) =>
        landToo && isBuilding(asset) && !asset.building_register_key && !written(asset)
          ? newAsset("land", pnu)
          : { ...asset, pnu },
      ),
    )
    .map((asset, order_number) => ({ ...asset, is_primary: order_number === 0, order_number }));
}

/** Whether a parcel can be kept: only of an answer the land goes with, and land itself is offered parcel by parcel. */
export const keepsLand = ({
  category,
  scope,
}: Pick<CreateListingFormValues, "category" | "scope">): boolean =>
  category !== "land" && scope !== "building_only" && scope !== "part";

/** The body of `POST /v1/listings`: the form's values as the contract's fields. */
export function createListingBody(values: CreateListingFormValues): Record<string, unknown> {
  const named: readonly string[] = DEAL_AMOUNTS[values.deal_type];
  const amounts = Object.fromEntries(
    AMOUNTS.filter((field) => named.includes(field)).map((field) => [field, values[field]]),
  );
  const text = values.description.trim();
  const assets = assetsOf(values);
  const scope = values.category === "land" ? (values.scope ?? "all") : values.scope;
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
    ...(scope === "unsaid" ? {} : { scope }),
    ...(keepsLand(values) && values.kept.length > 0 ? { excluded_place_ids: values.kept } : {}),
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
  return [...byParcel].map(([pnu, assets]) => ({ pnu, assets }));
}

/** A listing's fields as the form's values, for its edit. */
export function listingFormValues(listing: Listing): CreateListingFormValues {
  return {
    places: placesOf(listing),
    category: listing.category as CreateListingFormValues["category"],
    deal_type: listing.deal_type,
    scope: scopeOf(listing) ?? "unsaid",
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
  for (const field of [...AMOUNTS, "excluded_place_ids"]) {
    if (!(field in edited)) delete body[field];
  }
  const before = listingFormValues(listing);
  const offered = (places: readonly Place[]) =>
    JSON.stringify(places.map(({ pnu, assets }) => [pnu, assets]));
  if (offered(values.places) === offered(before.places)) {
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
