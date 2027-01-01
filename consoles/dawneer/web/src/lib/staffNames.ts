// The names of the staff a screen holds only the numbers of.
import { staffNames } from "@perfectory/platform/staff-accounts";
import { shortId } from "./documents";
import { useNames } from "./names";

/** Who a staff number is: their name, or `직원` and the short of `other`, by default the number itself. */
export type StaffNameOf = (id: string, other?: string) => string;

const isNumber = (id: string | null | undefined): id is string => /^\d{1,40}$/.test(id ?? "");

/** Names the staff whose sign-in numbers `ids` are; what is no number is not asked. */
export function useStaffNames(ids: readonly (string | null | undefined)[]): StaffNameOf {
  const { names, waits } = useNames("staff-names", ids.filter(isNumber), 100, async (asked) => {
    const { items } = (await staffNames({ query: { ids: asked.join(",") } })).data;
    const found = new Map(items.map(({ user_id, name }) => [user_id, name]));
    return asked.map((id) => [id, found.get(id)]);
  });
  return (id, other = id) => names.get(id) ?? (waits && isNumber(id) && !names.has(id) ? "직원" : `직원 ${shortId(other)}`);
}
