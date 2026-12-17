export type { components, paths } from "./generated/schema";
export {
  cardSearchSortValues,
  contactVisibilityValues,
  landUseTypeValues,
  listingStatusValues,
  listingTypeValues,
  transactionTypeValues,
} from "./generated/schema";

import type { components } from "./generated/schema";

type Schemas = components["schemas"];
export type CardSearchSort = Schemas["CardSearchSort"];
export type ContactVisibility = Schemas["ContactVisibility"];
export type LandUseType = Schemas["LandUseType"];
export type ListingFilter = Schemas["ListingFilter"];
export type ListingStatus = Schemas["ListingStatus"];
export type ListingType = Schemas["ListingType"];
export type TransactionType = Schemas["TransactionType"];

import openapi from "../../services/gongzzang-api/openapi.json";
import * as generated from "./generated/schema";

/**
 * The listing filter catalog as the API publishes it (`components.schemas.ListingFilter`, from
 * the listings section of `platforms/foundation-platform/config/filter-catalog.contract.json`; root ADR-0655 E4, SSOT item 4).
 * The web reads its filter names and value types from here and spells none of them.
 */
export const listingFilterSchema = openapi.components.schemas.ListingFilter;

/** Zooms the listing marker tile API serves, and the band where it carries one marker per listing (SSOT item 15). */
export const listingMarkerTileZoom = openapi.components.schemas.ListingMarkerTileZoom;
export const listingMarkerExactZoom = openapi.components.schemas.ListingMarkerExactZoom;

/** Listing title and description lengths in characters, as the API's value objects count them (SSOT item 27). */
export const listingTitleSchema = openapi.components.schemas.ListingTitle;
export const listingDescriptionSchema = openapi.components.schemas.ListingDescription;

/** Which amounts each transaction type takes (`true` = required, `false` = must be empty), from the domain's rule (SSOT item 33). */
export const transactionTypeRequiredAmounts: Record<
  TransactionType,
  { deposit_krw: boolean; monthly_rent_krw: boolean }
> = openapi.components.schemas.TransactionType["x-required-amounts"];

/** The generated value list a schema `$ref` names (`#/components/schemas/ListingType` → `listingTypeValues`). */
export function valueListOf(reference: string): readonly string[] | undefined {
  const name = reference.split("/").pop() ?? "";
  const key = `${name.charAt(0).toLowerCase()}${name.slice(1)}Values`;
  const list = (generated as Record<string, unknown>)[key];
  return Array.isArray(list) ? (list as readonly string[]) : undefined;
}
