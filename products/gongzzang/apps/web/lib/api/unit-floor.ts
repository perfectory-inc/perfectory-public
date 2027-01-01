import type { Unit } from "@/lib/parcels/parcel";

/** The `panels.parcel.floors` messages a floor is written with. */
export type FloorMessages = (key: `unitFloor.${Kind}`, values: { number: number }) => string;

type Floor = {
  readonly floor_kind: string | null;
  readonly floor_number?: number | null;
  readonly floor_label?: string | null;
};
type Kind = Exclude<NonNullable<Unit["floor_kind"]>, "unknown">;

/** The floor kinds there are words for, and whether they are said with their number. */
const KINDS: Readonly<Record<Kind, boolean>> = {
  above_ground: true,
  basement: true,
  rooftop: false,
  all_floors: false,
  multi_floor_lower: true,
  multi_floor_upper: true,
};
const isKind = (kind: string): kind is Kind => Object.hasOwn(KINDS, kind);

/** A floor in words, or null when its source does not say which one it is. */
export function unitFloorText(
  { floor_kind: kind, floor_number: number, floor_label: label }: Floor,
  t: FloorMessages,
): string | null {
  if (kind === null) return label?.trim() || null;
  if (!isKind(kind) || (KINDS[kind] && number == null)) return null;
  return t(`unitFloor.${kind}`, { number: number ?? 0 });
}
