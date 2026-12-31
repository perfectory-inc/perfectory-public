/** @jsxImportSource @perfectory/ui */
import { type AccordionProps, InfoList, Stack, Table, Text } from "@perfectory/ui";
import type { GridPhoto } from "@perfectory/ui/photo-src";
import type { ReactNode } from "react";
import { UNSAID } from "./fact";
import { useSome } from "./use-some";

type Value = string | number | null | undefined | false;

/** What one sale's panel says, whoever sells it. A part it has nothing for is null. */
export interface SaleDetails {
  address: string | null;
  photos: readonly GridPhoto[];
  /** Short words beside how long is left. */
  marks: string[];
  /** Three to see at a glance. */
  glance: [string, string][];
  days: ReactNode;
  rights: ReactNode;
  items: ReactNode;
  record: AccordionProps["items"];
  /** `note`: where to see a paper we do not open. `appraisal`: one no file of is ready to open. */
  papers: { name: string; href?: string; note?: string; appraisal?: true }[];
}

/** Names and what the source wrote under them, its line breaks kept; a name it left empty is not shown. */
export function Written({ rows }: { rows: [string, Value][] }): ReactNode {
  const said = rows.filter(([, value]) => value != null && value !== false && value !== "");
  if (said.length === 0) return null;
  return (
    <InfoList
      rows={said.map(([name, value]) => [
        name,
        <Text key={name} typography="body-small" lines>
          {String(value)}
        </Text>,
      ])}
    />
  );
}

/** The source's own table: its columns any of its rows fills. The first names the row. */
export function SourceTable({
  label,
  heads,
  rows,
}: {
  label: string;
  heads: string[];
  rows: Value[][];
}): ReactNode {
  const { some, more } = useSome(rows);
  const filled = heads
    .map((title, at) => ({ title, at }))
    .filter(({ at }) => rows.some((row) => row[at]));
  if (rows.length === 0 || filled.length === 0) return null;
  const table = (
    <Table<Value[]>
      label={label}
      rows={some}
      rowKey={(_, at) => at}
      columns={filled.map(({ title, at }, column) => ({
        title,
        rowHeader: column === 0,
        nowrap: rows.every((row) => String(row[at] || "").length <= 16),
        wide: rows.some((row) => String(row[at] || "").length > 40),
        // The first names the row, so it is never blank.
        cell: (row) => row[at] || (column === 0 ? UNSAID : ""),
      }))}
    />
  );
  return more ? (
    <Stack gap="12">
      {table}
      {more}
    </Stack>
  ) : (
    table
  );
}
