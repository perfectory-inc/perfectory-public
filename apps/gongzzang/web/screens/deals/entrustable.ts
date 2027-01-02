import type { MyListing } from "@/lib/listings/mutations";
import { standingOf } from "../sell/standing";

/** 중개를 맡길 수 있는 내 매물: 손님에게 보이는 직거래 매매. */
export const isEntrustable = ({ listing, state }: Pick<MyListing, "listing" | "state">): boolean =>
  listing.deal_type === "sale" &&
  listing.transaction_method === "direct" &&
  standingOf(state) === "shown";
