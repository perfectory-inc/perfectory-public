import { z } from "zod";
import {
  type OfficialPriceHistory,
  OfficialPriceHistorySchema,
  PnuSchema,
} from "@/lib/api/building-edge";
import { assertSameLot, edgeDocument } from "@/lib/api/edge-document";
import { env } from "@/lib/public-env";
import { UnitPriceByPnuSchema as Generated } from "./unit-price.generated";

// A unit's official price history is its own by-PNU document, apart from the building
// document: a monthly price vintage never rebuilds the buildings. The two join here by unit
// id. A document is one building of one PNU (a large complex's PNU outgrew the edge's
// whole-read bound), keyed by the building's id, or the nil UUID for the units no building
// holds. The document's shape is the schema registry's, narrowed to what the panel reads; this
// file only tightens the PNU and the price history to the building document's.
export const DocumentSchema = Generated.extend({
  pnu: PnuSchema,
  units: z.array(
    z.object({ id: z.string().uuid(), official_price_history: OfficialPriceHistorySchema }),
  ),
});

/** Each priced unit's history by unit id; a unit absent from it has no published price. */
export type UnitPrices = ReadonlyMap<string, OfficialPriceHistory>;

/** A building none of whose units has a price is not served: 404 is "no prices", not a failure. */
export async function fetchUnitPrices(
  pnu: string,
  buildingId: string,
  signal?: AbortSignal,
): Promise<UnitPrices> {
  PnuSchema.parse(pnu);
  z.string().uuid().parse(buildingId);
  const url = `${env.NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL}/v1/unit-prices/by-pnu/${pnu}/${buildingId}`;
  const body = await edgeDocument("unit price", url, signal);
  if (body === undefined) return new Map();
  const document = DocumentSchema.parse(body);
  assertSameLot("unit price", document.pnu, pnu);
  if (document.building_id !== buildingId) {
    throw new Error("unit price edge response names another building");
  }
  return new Map(document.units.map((unit) => [unit.id, unit.official_price_history]));
}
