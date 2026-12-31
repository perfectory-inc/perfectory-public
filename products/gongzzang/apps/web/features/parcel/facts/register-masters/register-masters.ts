import * as z from "zod/mini";
import { PnuSchema } from "@/lib/api/building-edge";
import { parcelLaneDocument } from "@/lib/api/edge-document";
import { ParcelRegisterMastersByPnuSchema as Generated } from "./register-masters.generated";

// A parcel's 건축물대장 총괄표제부 (one per site of several buildings) is its own by-PNU document on the
// parcel edge (`parcel-register-masters` lane): each site in the provider's words
// (대지면적, 건축면적, 연면적, 주용도, 주·부속건축물수, 총주차수, 허가·착공·사용승인일). The document's
// shape is the schema registry's.
export const DocumentSchema = z.extend(Generated, { pnu: PnuSchema });

export type RegisterMasters = z.infer<typeof DocumentSchema>["register_masters"] & {
  total: number;
};

/** A parcel the lane has no document for (not published yet, or no site): null, not a failure. */
export async function fetchRegisterMasters(
  pnu: string,
  signal?: AbortSignal,
): Promise<RegisterMasters | null> {
  const document = await parcelLaneDocument("register-masters", DocumentSchema, pnu, signal);
  if (document === null) return null;
  return {
    ...document.register_masters,
    total: document.register_master_total ?? document.register_masters.records.length,
  };
}
