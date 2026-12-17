export type { components, paths } from "./generated/schema";
export {
  contactVisibilityValues,
  landUseTypeValues,
  listingStatusValues,
  listingTypeValues,
  transactionTypeValues,
} from "./generated/schema";

import type { components } from "./generated/schema";

type Schemas = components["schemas"];
export type ContactVisibility = Schemas["ContactVisibility"];
export type LandUseType = Schemas["LandUseType"];
export type ListingStatus = Schemas["ListingStatus"];
export type ListingType = Schemas["ListingType"];
export type TransactionType = Schemas["TransactionType"];

import openapi from "../../services/gongzzang-api/openapi.json";

/** Listing title and description lengths in characters, as the API's value objects count them (SSOT item 27). */
export const listingTitleSchema = openapi.components.schemas.ListingTitle;
export const listingDescriptionSchema = openapi.components.schemas.ListingDescription;

/** Which amounts each transaction type takes (`true` = required, `false` = must be empty), from the domain's rule (SSOT item 33). */
export const transactionTypeRequiredAmounts: Record<
  TransactionType,
  { deposit_krw: boolean; monthly_rent_krw: boolean }
> = openapi.components.schemas.TransactionType["x-required-amounts"];
