import type { Listing } from "@/lib/listings/platform";

export type Asset = Listing["assets"][number];
export type AssetType = Asset["asset_type"];

/**
 * How a member writes an option. `held` is a bare yes the imported listings carry beside the fields that say it: shown
 * while it is there, to be taken off. `kept` is not asked, and stays as it is.
 */
export type FieldKind = "number" | "count" | "yes" | "many" | "one" | "cranes" | "held" | "kept";

type FieldsOf<Key extends keyof Asset> = Record<keyof NonNullable<Asset[Key]>, FieldKind>;

/** The contract's options of each kind of asset, in the order they are asked: the most written ones first. */
const BUILDING: FieldsOf<"building_options"> = {
  floor_height_m: "number",
  contract_power_kw: "number",
  vehicle_access_types: "many",
  access_road_width_m: "number",
  hoist_cranes: "cranes",
  parking_outdoor: "count",
  door_height_m: "number",
  sewage_treatment_methods: "many",
  directions: "many",
  entrance_height_m: "number",
  floor_load_kg_m2: "number",
  has_elevator: "yes",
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
const LAND: FieldsOf<"land_options"> = {
  electricity_connected: "yes",
  electricity_available: "yes",
  gas_connected: "yes",
  gas_available: "yes",
  water_connected: "yes",
  water_available: "yes",
};
const UNIT: FieldsOf<"unit_options"> = {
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
  is_knowledge_center: "yes",
  directions: "many",
  has_floor_height: "held",
  has_floor_load: "held",
  industry_codes: "kept",
};

export const FIELDS = { building: BUILDING, land: LAND, unit: UNIT } as const satisfies Record<
  AssetType,
  Record<string, FieldKind>
>;

/** Where an asset's options stand in it. */
export const OPTIONS_KEY = {
  building: "building_options",
  land: "land_options",
  unit: "unit_options",
} as const satisfies Record<AssetType, keyof Asset>;

/** The fields open at once; the rest stand behind "더 적기". */
export const FIRST_FIELDS = 8;

export type Options = Readonly<Record<string, unknown>>;

export function optionsOf(asset: Asset): Options {
  return (asset[OPTIONS_KEY[asset.asset_type]] ?? {}) as Options;
}

/** `asset` with `options`, or with none when nothing is written. */
export function withOptions(asset: Asset, options: Options): Asset {
  const { [OPTIONS_KEY[asset.asset_type]]: _before, ...rest } = asset;
  return (
    Object.keys(options).length > 0 ? { ...rest, [OPTIONS_KEY[asset.asset_type]]: options } : rest
  ) as Asset;
}

/** `options` with `name` said to be `value`; an empty value takes the field off. */
export function withOption(options: Options, name: string, value: unknown): Options {
  const { [name]: _before, ...rest } = options;
  const unsaid = value === null || value === false || (Array.isArray(value) && value.length === 0);
  return unsaid ? rest : { ...options, [name]: value };
}
