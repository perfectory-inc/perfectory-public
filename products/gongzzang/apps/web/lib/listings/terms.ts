import { koreaToday } from "@perfectory/korean";
import type { ListingFields } from "@perfectory/platform/listing";
import type { Answers } from "@/lib/listings/schema";

/** The terms of a deal a member may leave unsaid: who uses it now, when it can be moved into, what the price holds. */
export const TERMS = [
  "occupancy",
  "move_in_type",
  "available_from",
  "move_in_negotiable",
  "management_fee_krw",
  "leaseback",
  "equipment_included",
] as const satisfies readonly (keyof ListingFields)[];
export type Terms = Readonly<Partial<Pick<ListingFields, (typeof TERMS)[number]>>>;

type Of = Pick<Answers, "category" | "deal_type" | "scope" | "terms">;

/** Which are asked of these answers. One said before stays asked where the deal still has it, so it can be changed. */
export function termsAsked({ category, deal_type, scope, terms }: Of) {
  const built = category !== "land";
  const user = terms.occupancy?.kind;
  return {
    moveIn:
      built ||
      [terms.move_in_type, terms.available_from, terms.move_in_negotiable].some(
        (said) => said !== undefined,
      ),
    fee:
      (built && (deal_type === "lease" || scope === "part")) ||
      terms.management_fee_krw !== undefined,
    // Only an owner who uses it can stay on as a tenant.
    leaseback:
      deal_type === "sale" &&
      (user === "owner_occupied" ? built || !!terms.leaseback : !user && !!terms.leaseback),
    equipment: built,
  };
}

/** The terms as they are sent: those asked, and a day to move in only with its day. */
export function termsOf(answers: Of): Terms {
  const { leaseback, equipment_included: equipment, move_in_type: moveIn, ...rest } = answers.terms;
  const asked = termsAsked(answers);
  return {
    ...rest,
    ...(moveIn && (moveIn === "immediate" || rest.available_from) && { move_in_type: moveIn }),
    ...(asked.leaseback && leaseback && { leaseback }),
    ...(asked.equipment && equipment !== undefined && { equipment_included: equipment }),
  };
}

/** What who uses it says of when it can be moved into: empty is now, a tenant's last day is that day. */
function moveInOf({ occupancy }: Terms): Terms {
  if (occupancy?.kind === "vacant") return { move_in_type: "immediate" };
  const ends = occupancy?.ends_on;
  return ends && ends > koreaToday()
    ? { move_in_type: "date_specified", available_from: ends }
    : {};
}

/** `terms` with when it can be moved into, where who uses it says so. What the member wrote themselves stays. */
export function withMoveIn(terms: Terms, was: Terms = terms): Terms {
  const { move_in_type: type, available_from: day, ...rest } = terms;
  const filled = moveInOf(was);
  const written = type && (type !== filled.move_in_type || day !== filled.available_from);
  return written ? terms : { ...rest, ...moveInOf(terms) };
}

/** When it can be moved into: a day still to come, or "now"; a day gone by is now. */
export function movesOn({ move_in_type, available_from }: Terms): string | null {
  if (available_from && available_from > koreaToday()) return available_from;
  return move_in_type ? "now" : null;
}
