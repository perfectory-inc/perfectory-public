// What the 자료 상태 list derives from Foundation's `data-status`. The states and their reasons are the
// judge's (`orchestration/foundation_dagster/data_status.py`); this only puts sources of one name on one line and counts.
import { groupBy } from "es-toolkit";

import type { DataState, DataStatus } from "@perfectory/platform/data-catalog";

/** Worst first; a line of several sources has the worst state any of them has. */
export const DATA_STATES: readonly DataState[] = ["failed", "late", "paused", "unjudged", "ok", "not_collected"];

export const DATA_STATE_WORD: Record<DataState, string> = {
  failed: "실패",
  late: "늦음",
  paused: "일부러 멈춤",
  unjudged: "확인 전",
  ok: "정상",
  not_collected: "받지 않음",
};

export interface DataLine {
  name: string;
  state: DataState;
  why: string;
  lane: string | null;
  cadence: string;
  screens: string[];
  /** When something new of it last came, ISO-8601. */
  newestAt: string | null;
  /** The newest day its provider says the data is of, `YYYY-MM-DD`. */
  asOf: string | null;
}

const rank = (state: DataState) => DATA_STATES.indexOf(state);
const latest = (values: (string | null | undefined)[]) =>
  values.reduce<string | null>((newest, value) => (value && (!newest || value > newest) ? value : newest), null);

/** One line per name, the bad ones first, then by name. */
export function dataLines(status: DataStatus): DataLine[] {
  return Object.entries(groupBy(Object.values(status.sources), (source) => source.name))
    .map(([name, sources]): DataLine => {
      const worst = sources.reduce((bad, source) => (rank(source.state) < rank(bad.state) ? source : bad));
      return {
        name,
        state: worst.state,
        why: worst.why,
        lane: worst.lane ?? null,
        cadence: [...new Set(sources.flatMap((source) => source.cadence ?? []))].join("·"),
        screens: [...new Set(sources.flatMap((source) => source.screens))].sort((a, b) => a.localeCompare(b)),
        newestAt: latest(sources.map((source) => source.newest_at)),
        asOf: latest(sources.map((source) => source.as_of)),
      };
    })
    .sort((a, b) => rank(a.state) - rank(b.state) || a.name.localeCompare(b.name));
}

/** How many lines are in each state; they add up to the lines. */
export function countStates(lines: DataLine[]): Record<DataState, number> {
  const counts = { failed: 0, late: 0, paused: 0, unjudged: 0, ok: 0, not_collected: 0 };
  for (const line of lines) counts[line.state] += 1;
  return counts;
}
