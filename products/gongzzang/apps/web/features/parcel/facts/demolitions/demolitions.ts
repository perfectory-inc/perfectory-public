import { formatSourceDay } from "@perfectory/korean";
import * as z from "zod/mini";
import { PnuSchema } from "@/lib/api/building-edge";
import { parcelLaneDocument } from "@/lib/api/edge-document";
import { ParcelDemolitionsByPnuSchema as Generated } from "./demolitions.generated";

// A parcel's buildings that are gone are their own by-PNU document on the parcel edge
// (`parcel-demolitions` lane), from the 건축인허가 철거멸실관리대장 (data.go.kr 15044683) and the
// 폐쇄말소대장, each in the provider's words. The document's shape is the schema registry's.
export const DocumentSchema = z.extend(Generated, { pnu: PnuSchema });

export type Demolitions = z.infer<typeof DocumentSchema>["demolitions"] & {
  total: number;
};
export type DemolitionRecord = Demolitions["records"][number];

/** A parcel the lane has no document for (not published yet, or no building gone): null, not a failure. */
export async function fetchDemolitions(
  pnu: string,
  signal?: AbortSignal,
): Promise<Demolitions | null> {
  const document = await parcelLaneDocument("demolitions", DocumentSchema, pnu, signal);
  if (document === null) return null;
  return {
    ...document.demolitions,
    total: document.demolition_total ?? document.demolitions.records.length,
  };
}

/** The report's date line: 철거멸실일, or else 철거시작일~철거종료일, or null when it has none. */
export function reportDates(record: DemolitionRecord): string | null {
  if (record.demolition_loss_date) return formatSourceDay(record.demolition_loss_date);
  const span = [record.demolition_start_date, record.demolition_end_date].filter(
    (d): d is string => !!d,
  );
  return span.length > 0 ? span.map(formatSourceDay).join("~") : null;
}
