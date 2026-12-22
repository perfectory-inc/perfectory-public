import type { z } from "zod";
import { PnuSchema } from "./building-edge";
import { parcelLaneDocument } from "./edge-document";
import { ParcelFactoriesByPnuSchema as Generated } from "./factories.generated";

// The registered factories on a parcel are their own by-PNU document on the parcel edge
// (`parcel-factories` lane), from 한국산업단지공단 전국등록공장현황: each factory in the
// provider's words (회사명, 단지명, 생산품). The document's shape is the schema registry's.
export const FactoriesDocumentSchema = Generated.extend({ pnu: PnuSchema });

export type Factories = z.infer<typeof FactoriesDocumentSchema>["factories"] & {
  total: number;
};
export type FactoryRecord = Factories["records"][number];

/** A parcel the lane has no document for (not published yet, or no factory): null, not a failure. */
export async function fetchFactories(pnu: string, signal?: AbortSignal): Promise<Factories | null> {
  const document = await parcelLaneDocument("factories", FactoriesDocumentSchema, pnu, signal);
  if (document === null) return null;
  return {
    ...document.factories,
    total: document.factory_total ?? document.factories.records.length,
  };
}
