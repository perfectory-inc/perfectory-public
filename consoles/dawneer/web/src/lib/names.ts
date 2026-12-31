// The names of what a screen holds only the numbers of.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { chunk, uniq } from "es-toolkit";

type Names = ReadonlyMap<string, string | undefined>;

/**
 * Names each of `numbers`, `most` at a time. One that any screen has asked for is not asked again: `kind` is what they are
 * numbers of. `waits`: some have no answer yet.
 */
export function useNames(
  kind: string,
  numbers: readonly string[],
  most: number,
  ask: (numbers: string[]) => Promise<(readonly [string, string | undefined])[]>,
): { names: Names; waits: boolean } {
  const queries = useQueryClient();
  const known = () => new Map(queries.getQueriesData<Names>({ queryKey: [kind] }).flatMap(([, names]) => [...(names ?? [])]));
  const asked = uniq(numbers).sort();
  const found = useQuery({
    queryKey: [kind, asked],
    queryFn: async (): Promise<Names> => {
      const had = known();
      const answers = await Promise.all(chunk(asked.filter((one) => !had.has(one)), most).map(ask));
      return new Map([...had, ...answers.flat()]);
    },
    enabled: asked.length > 0,
    staleTime: Number.POSITIVE_INFINITY,
    placeholderData: known,
  });
  return { names: found.data ?? known(), waits: found.isPlaceholderData };
}
