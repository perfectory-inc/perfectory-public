// The listing contract's facilities of a building or a unit and utilities of a parcel (config/listing.contract.json)
// as label–value rows: what the seller filled, in the contract's order, in the words the contract names them by.

import { formatNumber } from "@perfectory/korean";

/** Labels a field (`fields.<key>`) or an enum value (`values.<key>.<value>`); `null` when it has no message. */
export type Label = (key: string) => string | null;

function present(value: unknown): boolean {
  return !(
    value === null ||
    value === undefined ||
    value === false ||
    value === "" ||
    (Array.isArray(value) && value.length === 0)
  );
}

function shown(key: string, value: unknown, label: Label, yes: string): string | null {
  if (value === true) return yes;
  if (value === 0) return label(`values.${key}.0`);
  if (typeof value === "number") return formatNumber(value);
  if (typeof value === "string") return label(`values.${key}.${value}`) ?? value;
  if (!Array.isArray(value)) return null;
  const parts = value.map((item) => {
    if (typeof item === "string") return label(`values.${key}.${item}`) ?? item;
    // A hoist or crane: its kind and rated load.
    const crane = item as { lifting_type?: string; capacity_ton?: number };
    const kind = crane.lifting_type ? label(`values.lifting_type.${crane.lifting_type}`) : null;
    return [kind, crane.capacity_ton != null ? `${crane.capacity_ton}t` : null]
      .filter(Boolean)
      .join(" ");
  });
  return parts.filter(Boolean).join(", ") || null;
}

/**
 * The filled options as `[label, value]` rows. A yes/no that only opens other fields (`has_parking` before
 * `parking_outdoor`, `wastewater_treatment_self` before its capacity) is left out when one of them is filled; a
 * field with no message is left out, and so is a zero unless it has a word of its own (`values.<key>.0`), said without
 * the unit.
 */
export function optionRows(
  options: Record<string, unknown> | null | undefined,
  label: Label,
  yes: string,
): Array<[string, string]> {
  if (!options) return [];
  const filled = Object.keys(options).filter((key) => present(options[key]));
  const rows: Array<[string, string]> = [];
  for (const key of filled) {
    const stem = key.replace(/^has_/, "");
    if (options[key] === true && filled.some((other) => other !== key && other.includes(stem))) {
      continue;
    }
    const name = label(`fields.${key}`);
    const value = shown(key, options[key], label, yes);
    if (name && value) rows.push([options[key] === 0 ? name.replace(/ \(.+\)$/, "") : name, value]);
  }
  return rows;
}
