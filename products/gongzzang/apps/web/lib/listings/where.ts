import type { BuildingUnit } from "@/lib/api/building-units";
import type { Building, BuildingsResponse } from "@/lib/api/buildings";
import { compareHoName, unitFloorRank } from "@/lib/api/unit-floor";
import type { Asset } from "@/lib/listings/asset-fields";
import { isBuilding, newAsset } from "@/lib/listings/schema";
import { floorsOf, type OfferedFloor, sameFloor } from "@/lib/listings/units";

/**
 * Where in an address a listing's part is, as one list: its buildings, their floors, the floors' units. What is picked
 * is a set of units and floors, and the listing's lines are made of that set alone, so the same place picked in any way
 * is written the same: by its units where the register divides the building, by its floors where it does not.
 */

/** A floor as it is said; its units, or the floor itself where the register divides none. */
export interface FloorLine {
  readonly text: string | null;
  readonly floor: OfferedFloor | null;
  readonly units: readonly BuildingUnit[];
}

export interface BuildingLine {
  /** None of units the register ties to no building, or where it names nothing at all. */
  readonly building: Building | null;
  /** Whether the register divides it into units. */
  readonly divided: boolean;
  readonly floors: readonly FloorLine[];
}

export type FloorText = (floor: BuildingUnit | OfferedFloor) => string | null;

const keyOf = ({ building }: BuildingLine) => building?.register_pk ?? "";

/** The units by floor, bottom to top. A document that only says a floor in words has it placed by the building's floors. */
function floorLines(
  units: readonly BuildingUnit[],
  registered: readonly OfferedFloor[],
  textOf: FloorText,
): FloorLine[] {
  const byFloor = new Map<string | null, BuildingUnit[]>();
  for (const unit of [...units].sort(compareHoName)) {
    const text = textOf(unit);
    byFloor.set(text, [...(byFloor.get(text) ?? []), unit]);
  }
  const rank = ({ text, units: [unit] }: FloorLine) => {
    const own = unit ? unitFloorRank(unit) : Number.POSITIVE_INFINITY;
    if (own !== Number.POSITIVE_INFINITY) return own;
    const said = registered.findIndex((floor) => textOf(floor) === text);
    return said < 0 ? Number.MAX_VALUE : said;
  };
  return [...byFloor]
    .map(([text, on]): FloorLine => ({ text, floor: null, units: on }))
    .sort((a, b) => rank(a) - rank(b));
}

/** What the register names at an address; one unnamed building where it names nothing. */
export function linesOf(
  { buildings, unlinked_units }: BuildingsResponse,
  textOf: FloorText,
): BuildingLine[] {
  const lines = buildings.map((building): BuildingLine => {
    const floors = floorsOf(building);
    return building.units.length > 0
      ? { building, divided: true, floors: floorLines(building.units, floors, textOf) }
      : {
          building,
          divided: false,
          floors: floors.map((floor) => ({ text: textOf(floor), floor, units: [] })),
        };
  });
  // The register writes some units twice, once tied to their building and once not.
  const said = (unit: BuildingUnit) =>
    [unit.dong_name, textOf(unit), unit.ho_name, unit.exclusive_area_m2].join();
  const tied = new Set(buildings.flatMap(({ units }) => units.map(said)));
  const loose = unlinked_units.filter((unit) => !tied.has(said(unit)));
  if (loose.length > 0) {
    lines.push({ building: null, divided: true, floors: floorLines(loose, [], textOf) });
  }
  return lines.length > 0 ? lines : [{ building: null, divided: false, floors: [] }];
}

export const unitsIn = (line: BuildingLine) => line.floors.flatMap(({ units }) => units);

export interface Picked {
  readonly units: ReadonlySet<string>;
  /** The floors picked of each building not divided into units, by its register number. */
  readonly floors: ReadonlyMap<string, readonly OfferedFloor[]>;
}

const registeredOf = (line: BuildingLine) => line.floors.flatMap(({ floor }) => floor ?? []);

/** What the lines `assets` of a listing offer. */
export function pickedOf(lines: readonly BuildingLine[], assets: readonly Asset[]): Picked {
  const units = new Set(assets.flatMap(({ unit_id }) => unit_id ?? []));
  const floors = new Map<string, readonly OfferedFloor[]>();
  for (const { building_register_key, part } of assets.filter(isBuilding)) {
    const line = lines.find((other) => keyOf(other) === (building_register_key ?? ""));
    if (line?.divided) for (const { id } of unitsIn(line)) units.add(id);
    else if (line) floors.set(keyOf(line), part ? (part.floors ?? []) : registeredOf(line));
  }
  return { units, floors };
}

export type State = "all" | "some" | "none";

const stateOf = (picked: number, of: number): State =>
  picked === 0 ? "none" : picked < of ? "some" : "all";

export function floorState(picked: Picked, line: BuildingLine, { floor, units }: FloorLine): State {
  if (!floor) return stateOf(units.filter(({ id }) => picked.units.has(id)).length, units.length);
  const on = picked.floors.get(keyOf(line));
  return on?.some((other) => sameFloor(other, floor)) ? "all" : "none";
}

export function buildingState(picked: Picked, line: BuildingLine): State {
  const states = line.floors.map((floor) => floorState(picked, line, floor));
  if (states.length > 0 && states.every((state) => state === "all")) return "all";
  if (line.divided) return states.some((state) => state !== "none") ? "some" : "none";
  if (!picked.floors.has(keyOf(line))) return "none";
  return states.length === 0 ? "all" : "some";
}

/** `picked` with these units on, or off once all of them are. */
export function pressUnits(picked: Picked, units: readonly BuildingUnit[]): Picked {
  const off = units.every(({ id }) => picked.units.has(id));
  const to = new Set(picked.units);
  for (const { id } of units) off ? to.delete(id) : to.add(id);
  return { ...picked, units: to };
}

/** `picked` with `floor` of a building not divided on or off; with its last one off, the building is too. */
export function pressFloor(picked: Picked, line: BuildingLine, floor: OfferedFloor): Picked {
  const on = picked.floors.get(keyOf(line)) ?? [];
  const without = on.filter((other) => !sameFloor(other, floor));
  return withFloors(picked, line, without.length < on.length ? without : [...on, floor]);
}

export function withFloors(
  picked: Picked,
  line: BuildingLine,
  floors: readonly OfferedFloor[],
): Picked {
  const to = new Map(picked.floors);
  if (floors.length > 0) to.set(keyOf(line), floors);
  else to.delete(keyOf(line));
  return { ...picked, floors: to };
}

/** `picked` with all of a building on, or off once all of it is. */
export function pressBuilding(picked: Picked, line: BuildingLine): Picked {
  if (line.divided) return pressUnits(picked, unitsIn(line));
  const to = new Map(picked.floors);
  if (buildingState(picked, line) === "all") to.delete(keyOf(line));
  else to.set(keyOf(line), registeredOf(line));
  return { ...picked, floors: to };
}

/** What a seller writes of a building the register does not divide, when it is the only thing offered. */
export type Said = Pick<NonNullable<Asset["part"]>, "area_m2" | "unit_name">;

/**
 * The listing's lines for what is picked, in the register's order. One of several buildings with all its floors is that
 * building whole; of the only one, what is said is always a part. What `was` written of the same unit or building stays.
 */
export function assetsFor(
  lines: readonly BuildingLine[],
  picked: Picked,
  { area_m2, unit_name }: Said,
  pnu: string,
  was: readonly Asset[],
): Asset[] {
  const only = lines.length === 1;
  const unit = (unit_id: string) =>
    was.find((asset) => asset.unit_id === unit_id) ?? newAsset("unit", pnu, { unit_id });
  const alone =
    picked.units.size === 0 &&
    (only || lines.filter((line) => picked.floors.has(keyOf(line))).length === 1);
  const said = alone ? { ...(area_m2 && { area_m2 }), ...(unit_name && { unit_name }) } : {};
  const building = (line: BuildingLine): Asset => {
    const key = keyOf(line);
    const on = picked.floors.get(key) ?? [];
    const { part: _before, ...whole } =
      was.find((asset) => isBuilding(asset) && (asset.building_register_key ?? "") === key) ??
      newAsset("building", pnu, key ? { building_register_key: key } : {});
    const isWhole = buildingState(picked, line) === "all" && Object.keys(said).length === 0;
    if (!only && isWhole) return whole;
    // One picked before the register changed stays.
    const floors = [...on].sort((a, b) => unitFloorRank(a) - unitFloorRank(b));
    return { ...whole, part: { ...(floors.length > 0 && { floors }), ...said } };
  };
  const registered = lines.flatMap(unitsIn).map(({ id }) => id);
  const gone = [...picked.units].filter((id) => !registered.includes(id));
  return [
    ...lines.flatMap((line) => {
      if (line.divided) {
        return unitsIn(line)
          .filter(({ id }) => picked.units.has(id))
          .map(({ id }) => unit(id));
      }
      return only || picked.floors.has(keyOf(line)) ? [building(line)] : [];
    }),
    ...gone.map(unit),
  ];
}

export interface UnitGroup {
  /** The floor all of whose several units these are, as it is said. */
  readonly whole: string | null;
  readonly units: readonly BuildingUnit[];
}

/** The units `ids` name by where they are: a floor with all of its several units is one, any other each its own. */
export function unitGroups(lines: readonly BuildingLine[], ids: ReadonlySet<string>): UnitGroup[] {
  return lines
    .flatMap(({ floors }) => floors)
    .flatMap(({ text, units: on }): UnitGroup[] => {
      const units = on.filter(({ id }) => ids.has(id));
      return text && units.length > 1 && units.length === on.length
        ? [{ whole: text, units }]
        : units.map((unit) => ({ whole: null, units: [unit] }));
    });
}
