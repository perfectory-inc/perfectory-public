// The names of the staff a screen holds only the numbers of.
import { keepPreviousData, useQuery } from "@tanstack/react-query";

import type { DawneerClient } from "../api/client";
import { shortId } from "./documents";

/** Who a staff number is: their name, or `직원` and the short of `other`, by default the number itself. */
export type StaffNameOf = (id: string, other?: string) => string;

const isNumber = (id: string | null | undefined): id is string => /^\d{1,40}$/.test(id ?? "");

/** Names the staff whose sign-in numbers `ids` are; what is no number is not asked. */
export function useStaffNames(client: DawneerClient, ids: readonly (string | null | undefined)[]): StaffNameOf {
  // shortcut: the service names 100 at once; ask in parts when a screen can show more staff than that.
  const asked = [...new Set(ids.filter(isNumber))].sort().slice(0, 100);
  const found = useQuery({
    queryKey: ["staff-names", asked],
    queryFn: async () => new Map((await client.staffNames(asked)).map(({ user_id, name }) => [user_id, name])),
    enabled: asked.length > 0,
    staleTime: Number.POSITIVE_INFINITY,
    placeholderData: keepPreviousData,
  });
  return (id, other = id) => found.data?.get(id) ?? (isNumber(id) && found.isPending ? "직원" : `직원 ${shortId(other)}`);
}
