import { type AbstractIntlMessages, useTranslations } from "next-intl";
import type { ReactNode } from "react";
import type { DataThrough } from "@/lib/api/edge-document";
import type { ParcelDocument } from "@/lib/api/parcels";
import type { Place } from "@/lib/search/data-api";

/** A section of a category's page: its anchor tab and its content. */
export type Section = { id: string; label: string; content: ReactNode };

/** The parcel the panel is open on: its number, its own document, and the place its number stands for once read. */
export type Parcel = { pnu: string; data: ParcelDocument; place: Place | undefined };

/**
 * One kind of thing the panel says of a parcel: where it is read, what it shows, and its words. A folder of `facts/`
 * holds one, and `facts/index.ts` lists them in the panel's order.
 */
export interface ParcelFact<Answer = unknown> {
  id: string;
  /** Its words, read as `parcel.<id>`; `name` is what the panel calls it, in a tab or when it could not be read. */
  text: AbstractIntlMessages & { name: string };
  query(pnu: string): {
    queryKey: readonly string[];
    queryFn: (context: { signal: AbortSignal }) => Promise<Answer>;
    staleTime: number;
  };
  /** A fact with a page of its own: the number in the bottom bar, null for a parcel without the page. */
  count?(answer: Answer): number | null;
  /** What it shows, none when the parcel has nothing of it. `answer` is undefined until read, and when that failed. */
  sections(answer: Answer | undefined, parcel: Parcel): Section[];
}

/** A source's name with the day its data is reflected through, or alone when no day is known. */
export function useSource(through: DataThrough): (source: string, dataset: string) => string {
  const t = useTranslations("panels.parcel");
  return (source, dataset) => {
    const day = through[dataset];
    return day ? t("sourceThrough", { source, day }) : source;
  };
}

/** What stands where the source says nothing: a value is never made up. */
export const UNSAID = "-";

export function Group({
  title,
  note,
  children,
}: {
  title: string;
  note?: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-col gap-2 px-5 py-4">
      <h3 className="flex items-baseline justify-between gap-2 text-body-sm font-semibold text-ink">
        {title}
        {note && <span className="font-normal text-caption text-muted">{note}</span>}
      </h3>
      {children}
    </div>
  );
}

export function Rows({ rows }: { rows: [string, ReactNode][] }) {
  return (
    <dl className="grid grid-cols-[7.5em_1fr] gap-x-3 gap-y-1.5 text-body-sm">
      {rows.map(([label, value]) => (
        <div key={label} className="contents">
          <dt className="text-muted">{label}</dt>
          <dd className="text-ink tabular-nums">{value}</dd>
        </div>
      ))}
    </dl>
  );
}
