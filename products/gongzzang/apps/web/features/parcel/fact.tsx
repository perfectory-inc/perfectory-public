/** @jsxImportSource @perfectory/ui */
import { formatSourceDay } from "@perfectory/korean";
import { Badge, InfoList, List, ListRow, Stack, Text } from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { useAside } from "@/lib/aside";
import { asOf, editionQuery, type Parcel, type Section } from "@/lib/parcels/parcel";
import type { ParcelWords } from "./facts/words";

/** The folded rows of 「땅과 건물」, in their order. */
export const FOLDS = [
  "land",
  "building",
  "rules",
  "power",
  "factories",
  "permits",
  "nearby",
] as const;

/** What a fact says in its folded row: the gist while folded, and what unfolding shows. */
export type Said = {
  summary: string | null;
  content: ReactNode;
  /** Unfolded from the start. */
  open?: boolean;
};

/** The names of a fact's words. */
type WordOf<Id extends keyof ParcelWords> = Parameters<
  ReturnType<typeof useTranslations<`parcel.${Id}`>>["has"]
>[0];
type Words<Id extends keyof ParcelWords> = (
  key: WordOf<Id>,
  values?: Record<string, string | number>,
) => string;

/**
 * One kind of thing the panel says of a parcel: what it shows of the parcel's answer, and its words. A folder of `facts/`
 * holds one, and `facts/index.ts` lists them.
 */
export interface ParcelFact<Id extends keyof ParcelWords = keyof ParcelWords, Answer = unknown> {
  id: Id;
  /** Its words, read as `parcel.<id>`; `name` is what the panel calls it when it could not be read. */
  text: ParcelWords[Id];
  /** What it asks elsewhere, when the parcel's answer does not hold it. */
  query?(parcel: Parcel): {
    queryKey: readonly string[];
    queryFn: (context: { signal: AbortSignal }) => Promise<Answer>;
    staleTime: number;
  };
  /** Its folded row; without one the panel has a section of its own for it. */
  fold?: {
    under: (typeof FOLDS)[number];
    /** Null when the parcel has nothing of it. `t` reads its own words; `answer` is undefined when `query` failed. */
    say(parcel: Parcel, t: Words<Id>, answer: Answer | undefined): Said | null;
  };
}

/** A source's name with the day it tells `parcel` of, or alone when no day is known. */
export function useSource(parcel: Parcel): (section: Section, source?: string) => string {
  const t = useTranslations("panels.parcel");
  const edition = useAside(useRead(editionQuery), "edition");
  return (section, source) => {
    const day = asOf(edition, parcel, section);
    return [source, day && t("through", { day: formatSourceDay(day) })].filter(Boolean).join(" · ");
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
  note?: string | undefined;
  children: ReactNode;
}) {
  return (
    <Stack gap="8" as="section">
      <Stack gap="4">
        <Text as="p" typography="body-small" strong>
          {title}
        </Text>
        {note && (
          <Text as="p" typography="caption" color="tertiary">
            {note}
          </Text>
        )}
      </Stack>
      {children}
    </Stack>
  );
}

export function Rows({ rows }: { rows: [string, ReactNode][] }) {
  return <InfoList look="lines" rows={rows} />;
}

/** A quiet sentence: nothing here, or how much of it is shown. */
export function Quiet({ children }: { children: ReactNode }) {
  return (
    <Text as="p" typography="caption" color="tertiary">
      {children}
    </Text>
  );
}

/** The source's records, each its name and what else it says of it. */
export function Records({
  of,
  more,
}: {
  of: { title: string; notes: (string | null | false | undefined)[] }[];
  /** How many of all of them these are, when some are left out. */
  more?: string | false;
}) {
  return (
    <Stack gap="8">
      <List>
        {of.map(({ title, notes }, at) => (
          <ListRow
            // biome-ignore lint/suspicious/noArrayIndexKey: the source gives its records no id; their order is theirs.
            key={at}
            title={title}
            note={notes.filter(Boolean).join(" · ")}
          />
        ))}
      </List>
      {more && <Quiet>{more}</Quiet>}
    </Stack>
  );
}

/** Things that happened, each on its day: what it came to, and what it was. */
export function Dated({
  of,
}: {
  of: {
    day: string;
    value: string;
    notes: (string | null | false | undefined)[];
    /** What it is for its area, and how that compares with the others of its kind: a line each. */
    against?: readonly string[] | undefined;
    marks?: string[];
  }[];
}) {
  return (
    <Stack as="ul">
      {of.map(({ day, value, notes, against = [], marks = [] }, at) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: two may share a day and a value; their order is their identity.
        <Stack key={at} as="li">
          {/* One list a row: a list tells its rows apart by name, and here two names can be one day. */}
          <Rows
            rows={[
              [
                formatSourceDay(day),
                <Stack key="what" gap="4" align="end">
                  <Text typography="body-small" strong>
                    {value}
                  </Text>
                  <Text typography="caption" color="tertiary">
                    {notes.filter(Boolean).join(" · ")}
                  </Text>
                  {against.map((line) => (
                    <Text key={line} typography="caption" color="secondary">
                      {line}
                    </Text>
                  ))}
                  {marks.length > 0 && (
                    <Stack row wrap gap="4">
                      {marks.map((mark) => (
                        <Badge key={mark}>{mark}</Badge>
                      ))}
                    </Stack>
                  )}
                </Stack>,
              ],
            ]}
          />
        </Stack>
      ))}
    </Stack>
  );
}
