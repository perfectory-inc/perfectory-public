import own from "@/lib/i18n/messages/listings.ko.json";
import named from "./listing-words.json";

const { category, deal_type, form, visibility, transaction_method, kind, ...values } = named.values;
const { move_in_type, facility_type, ...facilities } = values;

/**
 * The words of a listing (`listings`): the screens' own, and the names the listing contract gives its properties
 * (`fields`) and their codes (`values`), generated from it. A list a listing has one of is read by the name on the left.
 */
export const listingWords = {
  listings: {
    ...own.listings,
    fields: named.fields,
    values: {
      ...own.listings.values,
      ...facilities,
      Category: category,
      DealType: deal_type,
      Form: form,
      Visibility: visibility,
      TransactionMethod: transaction_method,
      OccupancyKind: kind,
      MoveInType: move_in_type,
      FacilityType: facility_type,
    },
  },
};
