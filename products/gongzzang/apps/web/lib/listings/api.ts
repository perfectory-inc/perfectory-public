import { listingTypeValues, transactionTypeValues } from "@gongzzang/api-types";
import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { ListingFilters } from "@/lib/listings/filters";
import { toSearchParams } from "@/lib/listings/filters";

export const ListingCardSchema = z.object({
  id: z.string(),
  title: z.string(),
  listing_type: z.enum(listingTypeValues),
  transaction_type: z.enum(transactionTypeValues),
  price_krw: z.number().int(),
  deposit_krw: z.number().int().nullish(),
  monthly_rent_krw: z.number().int().nullish(),
  area_m2: z.number(),
  thumbnail_url: z.string().nullish(),
  view_count: z.number().int(),
  bookmark_count: z.number().int(),
  is_bookmarked: z.boolean(),
  created_at: z.string(), // ISO 8601
});

export type ListingCard = z.infer<typeof ListingCardSchema>;

export const ListingsResponseSchema = z.object({
  listings: z.array(ListingCardSchema),
  total: z.number().int(),
  page: z.number().int(),
  size: z.number().int(),
  has_next: z.boolean(),
});

export type ListingsResponse = z.infer<typeof ListingsResponseSchema>;

export interface FetchListingsInput {
  filters: ListingFilters;
  pnu?: string;
  page?: number;
  size?: number;
}

export async function fetchListings(
  input: FetchListingsInput,
  signal?: AbortSignal,
): Promise<ListingsResponse> {
  const sp = toSearchParams(input.filters);
  if (input.pnu) sp.set("pnu", input.pnu);
  if (input.page !== undefined) sp.set("page", String(input.page));
  if (input.size !== undefined) sp.set("size", String(input.size));

  const json = await apiProxyClient.listingsCollectionRead.getJson<unknown>({
    searchParams: sp,
    signal,
  });
  return ListingsResponseSchema.parse(json);
}
