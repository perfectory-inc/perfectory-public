import type { ParcelFact } from "../fact";
import { buildingPermits } from "./building-permits";
import { buildings } from "./buildings";
import { courtAuction } from "./court-auction";
import { demolitions } from "./demolitions";
import { energy } from "./energy";
import { factories } from "./factories";
import { land } from "./land";
import { listings } from "./listings";
import { nearby } from "./nearby";
import { publicAuction } from "./public-auction";
import { realTransaction } from "./real-transaction";
import { registerMasters } from "./register-masters";
import { rules } from "./rules";
import { subParcels } from "./sub-parcels";
import type { ParcelWords } from "./words";

/**
 * What the panel says of a parcel, in its order. A fact is added here and nowhere else: the panel, its words and its
 * failures all read this list.
 */
export const FACTS: readonly ParcelFact[] = [
  listings,
  publicAuction,
  courtAuction,
  realTransaction,
  land,
  factories,
  buildings,
  registerMasters,
  buildingPermits,
  nearby,
  subParcels,
  energy,
  demolitions,
  rules,
];

/** Every fact's own words, read as `parcel.<fact>`. */
export const factWords = {
  parcel: Object.fromEntries(FACTS.map(({ id, text }) => [id, text])) as ParcelWords,
};
