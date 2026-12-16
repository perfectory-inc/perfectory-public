import { listingFilterSchema, valueListOf } from "@gongzzang/api-types";

/** The slider the catalog names on the gte half of a gte/lte pair. */
export type SliderSpec = {
  scale: "linear" | "log";
  min: number;
  max: number;
  steps: number;
  unit?: string;
};

type FilterRule = {
  op: "in" | "gte" | "lte" | "prefix" | "eq";
  column: string;
  slider?: SliderSpec;
};

type CatalogProperty = {
  type?: string;
  description?: string;
  items?: { $ref?: string };
  allOf?: { $ref?: string }[];
  "x-filter": FilterRule;
};

/** One control of the filter panel, read from the catalog (SSOT item 4). */
export type FilterControl =
  | {
      kind: "in";
      name: string;
      values: readonly string[];
      valueSchema: string;
      description?: string;
    }
  | {
      kind: "eq";
      name: string;
      values: readonly string[];
      valueSchema: string;
      description?: string;
    }
  | {
      kind: "range";
      column: string;
      min: string;
      max: string;
      slider: SliderSpec;
      integer: boolean;
      description?: string;
    };

const schemaName = (reference: string) => reference.slice(reference.lastIndexOf("/") + 1);

/**
 * The panel's controls in the catalog's order (`x-order`): `in` → chips over the value list, a gte/lte pair on one
 * column → one slider, `eq` → one select. `prefix` (the region code) has no control until the
 * data API serves region names (root ADR-0655 E7).
 */
export function filterControls(
  schema: { properties: object; "x-order"?: readonly string[] } = listingFilterSchema,
): FilterControl[] {
  const byName = schema.properties as Record<string, CatalogProperty>;
  const order = schema["x-order"] ?? Object.keys(byName);
  const properties = order.map((name) => [name, byName[name] as CatalogProperty] as const);
  return properties.flatMap(([name, property]) => controlFor(name, property, properties) ?? []);
}

/** The control one catalog property draws; `undefined` for an lte half, a prefix, or no values. */
function controlFor(
  name: string,
  property: CatalogProperty,
  properties: readonly (readonly [string, CatalogProperty])[],
): FilterControl | undefined {
  const rule = property["x-filter"];
  const reference = property.items?.$ref ?? property.allOf?.[0]?.$ref;
  if ((rule.op === "in" || rule.op === "eq") && reference) {
    const values = valueListOf(reference);
    return values
      ? {
          kind: rule.op,
          name,
          values,
          valueSchema: schemaName(reference),
          description: property.description,
        }
      : undefined;
  }
  if (rule.op !== "gte" || !rule.slider) return undefined;
  const upper = properties.find(
    ([, other]) => other["x-filter"].op === "lte" && other["x-filter"].column === rule.column,
  );
  if (!upper) throw new Error(`${name}: a slider needs the lte filter on ${rule.column}`);
  return {
    kind: "range",
    column: rule.column,
    min: name,
    max: upper[0],
    slider: rule.slider,
    integer: property.type === "integer",
    description: property.description,
  };
}

/** Two significant digits: slider stops read as round numbers; the server filters what is sent. */
function roundSignificant(value: number): number {
  if (value === 0) return 0;
  const magnitude = 10 ** (Math.floor(Math.log10(Math.abs(value))) - 1);
  return Math.round(value / magnitude) * magnitude;
}

/** The value at slider position `position` (0..steps). */
export function sliderValue(spec: SliderSpec, position: number, integer = false): number {
  const t = Math.min(Math.max(position, 0), spec.steps) / spec.steps;
  const raw =
    spec.scale === "log"
      ? spec.min * (spec.max / spec.min) ** t
      : spec.min + (spec.max - spec.min) * t;
  const value = spec.scale === "log" ? roundSignificant(raw) : raw;
  return integer ? Math.round(value) : value;
}

/** The slider position whose stop is nearest `value` (on a log slider, nearest by ratio). */
export function sliderPosition(spec: SliderSpec, value: number): number {
  if (spec.scale === "linear") {
    const t = (value - spec.min) / (spec.max - spec.min);
    return Math.min(Math.max(Math.round(t * spec.steps), 0), spec.steps);
  }
  const distance = (stop: number) => Math.abs(Math.log(Math.max(value, 1) / stop));
  let nearest = 0;
  for (let position = 1; position <= spec.steps; position++)
    if (distance(sliderValue(spec, position)) < distance(sliderValue(spec, nearest)))
      nearest = position;
  return nearest;
}

/**
 * The slider's two thumbs as filter values: a thumb at its end means unbounded (`undefined`).
 */
export function rangeFromPositions(
  spec: SliderSpec,
  [low, high]: [number, number],
  integer = false,
): [number | undefined, number | undefined] {
  return [
    low <= 0 ? undefined : sliderValue(spec, low, integer),
    high >= spec.steps ? undefined : sliderValue(spec, high, integer),
  ];
}

/** The thumbs for set filter values; an unset bound sits at its end. */
export function positionsFromRange(
  spec: SliderSpec,
  [low, high]: [number | undefined, number | undefined],
): [number, number] {
  return [
    low === undefined ? 0 : sliderPosition(spec, low),
    high === undefined ? spec.steps : sliderPosition(spec, high),
  ];
}
