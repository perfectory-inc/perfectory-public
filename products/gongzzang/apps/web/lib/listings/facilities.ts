import type { Parcel, Space } from "@/lib/listings/platform";

export type Facilities = NonNullable<Space["facilities"]>;
/** What a parcel has of its own: electricity, gas and water. */
export type Utilities = Omit<Parcel, "pnu" | "place_id" | "place_unresolved_reason">;

/**
 * How a member writes an option. `held` is a bare yes the imported listings carry beside the fields that say it: shown
 * while it is there, to be taken off. `kept` is not asked, and stays as it is.
 */
export type FieldKind = "number" | "count" | "yes" | "many" | "one" | "cranes" | "held" | "kept";

/** What is asked of each, in the order it is asked: the most written ones first. */
const UNIT = {
  floor_height_m: "number",
  contract_power_kw: "number",
  floor_load_kg_m2: "number",
  elevator_count: "count",
  has_freight_elevator: "yes",
  has_drive_in: "yes",
  drive_in_vehicle_type: "one",
  has_parking: "yes",
  drive_in_structure: "one",
  hoist_cranes: "cranes",
  power_rate_type: "one",
  power_expansion_possible: "yes",
  directions: "many",
  toilet_count: "count",
  has_floor_height: "held",
  has_floor_load: "held",
  industry_codes: "kept",
} as const satisfies Partial<Record<keyof Facilities, FieldKind>>;
/** A unit that is a warehouse is asked what a warehouse is chosen by, too. */
const WAREHOUSE_UNIT = {
  warehouse_purposes: "many",
  dock_count: "count",
  vehicle_access_types: "many",
  ...UNIT,
} as const satisfies Partial<Record<keyof Facilities, FieldKind>>;
/** With the unit's, every field of the contract. */
const BUILDING: Partial<Record<keyof Facilities, FieldKind>> &
  Record<Exclude<keyof Facilities, keyof typeof UNIT>, FieldKind> = {
  floor_height_m: "number",
  contract_power_kw: "number",
  vehicle_access_types: "many",
  access_road_width_m: "number",
  hoist_cranes: "cranes",
  parking_outdoor: "count",
  door_height_m: "number",
  sewage_treatment_methods: "many",
  directions: "many",
  toilet_count: "count",
  entrance_height_m: "number",
  floor_load_kg_m2: "number",
  has_elevator: "yes",
  has_freight_elevator: "yes",
  dock_count: "count",
  dock_height_m: "number",
  parking_indoor: "count",
  power_expansion_possible: "yes",
  daily_power_usage_kwh: "number",
  insulation_ventilation_cooling: "many",
  has_clean_room: "yes",
  warehouse_purposes: "many",
  water_supply_usage_ton: "number",
  industrial_water_usage_ton: "number",
  groundwater_usage_ton: "number",
  sewage_treatment_capacity_ton: "number",
  wastewater_treatment_facility: "yes",
  wastewater_treatment_facility_capacity_ton: "number",
  wastewater_treatment_outsourced: "yes",
  wastewater_treatment_outsourced_capacity_ton: "number",
  wastewater_treatment_self: "yes",
  wastewater_treatment_self_capacity_ton: "number",
  has_floor_height: "held",
  has_floor_load: "held",
  has_hoist_crane: "held",
  has_dock: "held",
  has_insulation_ventilation: "held",
  has_parking: "held",
  has_vehicle_access: "held",
  has_water_supply: "held",
  has_sewage_treatment: "held",
  industry_codes: "kept",
};
const LAND: Record<keyof Utilities, FieldKind> = {
  electricity_connected: "yes",
  electricity_available: "yes",
  gas_connected: "yes",
  gas_available: "yes",
  water_connected: "yes",
  water_available: "yes",
};

export type FieldName = keyof Facilities | keyof Utilities;
export const FIELDS: Readonly<
  Record<
    "building" | "unit" | "warehouseUnit" | "land",
    Readonly<Partial<Record<FieldName, FieldKind>>>
  >
> = { building: BUILDING, unit: UNIT, warehouseUnit: WAREHOUSE_UNIT, land: LAND };

/** The fields open at once; the rest stand behind "더 적기". */
export const FIRST_FIELDS = 8;

export type Options = Readonly<Record<string, unknown>>;

export const facilitiesOf = (space: Space): Options => space.facilities ?? {};

/** `space` with `options`, or with none when nothing is written. */
export function withFacilities<Of extends Space>(space: Of, options: Options): Of {
  const { facilities: _before, ...rest } = space;
  return (Object.keys(options).length > 0 ? { ...rest, facilities: options } : rest) as Of;
}

/** `options` with `name` said to be `value`; an empty value takes the field off. */
export function withOption(options: Options, name: string, value: unknown): Options {
  const { [name]: _before, ...rest } = options;
  const unsaid = value === null || value === false || (Array.isArray(value) && value.length === 0);
  return unsaid ? rest : { ...options, [name]: value };
}
