import type { z } from "zod";
import { PnuSchema } from "@/lib/api/building-edge";
import { parcelLaneDocument } from "@/lib/api/edge-document";
import { ParcelEnergyByPnuSchema as Generated } from "./energy.generated";

// A parcel's building energy is its own by-PNU document on the parcel edge (`parcel-energy`
// lane), built from the 건축HUB 월별 전기·가스 files: the 지번's newest twelve usage months, each energy
// summed over the month's rows. 전기 is in the provider's stated unit (kWh); 가스 has no unit the
// provider states, so the panel shows its 사용량 as the source's number. The document's shape is the
// schema registry's, narrowed to what the panel reads.
export const DocumentSchema = Generated.extend({ pnu: PnuSchema });

export type Energy = z.infer<typeof DocumentSchema>["energy"];
export type EnergyMonth = Energy["months"][number];

/** A parcel the lane has no document for (not published yet, or no usage row): null, not a failure. */
export async function fetchEnergy(pnu: string, signal?: AbortSignal): Promise<Energy | null> {
  const document = await parcelLaneDocument("energy", DocumentSchema, pnu, signal);
  if (document === null) return null;
  return document.energy;
}

/** `YYYYMM` as `YYYY.MM`, the panel's month label; anything else as it came. */
export function monthLabel(useYm: string): string {
  return /^\d{6}$/.test(useYm) ? `${useYm.slice(0, 4)}.${useYm.slice(4)}` : useYm;
}

/** The months oldest first, for a chart read left to right. */
export function chronological(energy: Energy): EnergyMonth[] {
  return [...energy.months].sort((a, b) => a.use_ym.localeCompare(b.use_ym));
}

/** The largest 전기 사용량 of the window, the chart's full bar; 0 when no month has one. */
export function electricityPeak(energy: Energy): number {
  return Math.max(0, ...energy.months.map((m) => m.electricity_usage ?? 0));
}

/**
 * 도시가스: the newest month the 지번 used gas in, by its energy document, so a gas line reaches the
 * parcel. Null when no month of the window has a 사용량 above 0: the provider leaves out houses and 산업용 meters,
 * so "no row" says nothing about the pipe, and a row of 0 is no use.
 */
export function gasConnection(energy: Energy | null | undefined): { latestUseYm: string } | null {
  const months = (energy?.months ?? []).filter((month) => (month.gas_usage ?? 0) > 0);
  if (months.length === 0) return null;
  const latest = months.reduce((a, b) => (b.use_ym > a.use_ym ? b : a));
  return { latestUseYm: latest.use_ym };
}
