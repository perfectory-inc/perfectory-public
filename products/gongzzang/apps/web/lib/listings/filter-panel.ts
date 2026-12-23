import catalog from "./listing-filters.json";

/** The slider a range filter names in the listing contract. */
export type SliderSpec = {
  scale: "linear" | "log";
  min: number;
  max: number;
  steps: number;
  unit?: string;
};

/**
 * One listing filter as declared_definitions.py writes it: a listing contract property with `x-listing.filter`, or a
 * place attribute of the filter catalog (`prefix`: a code prefix; `labels`: the source's name of each value).
 */
export type ListingFilterSpec = {
  name: string;
  op: "in" | "range" | "eq" | "prefix";
  type: string;
  description: string;
  values?: readonly (string | boolean)[];
  labels?: Readonly<Record<string, string>>;
  slider?: SliderSpec;
};

/** The listing filters, in the contract's order: the ones the platform's list takes in a CQL2 filter. */
export const LISTING_FILTERS = catalog.filters as readonly ListingFilterSpec[];

/** Place attributes the listing service holds no value of yet: a filter on one keeps no listing, so none is offered. */
const NO_VALUES_YET = new Set(["jimok", "area_m2", "price_per_m2", "has_building"]);

/** One control of the filter bar, read from the contract (SSOT item 4). */
export type FilterControl =
  | {
      kind: "in" | "eq";
      name: string;
      values: readonly (string | boolean)[];
      valueSchema: string;
      labels?: Readonly<Record<string, string>>;
      description: string;
    }
  | { kind: "range"; name: string; slider: SliderSpec; integer: boolean; description: string };

/** `deal_type` → `DealType`: the message group of a filter's value labels (`listings.values.DealType.sale`). */
const schemaName = (name: string) =>
  name.replace(/(^|_)([a-z])/g, (_, _sep: string, letter: string) => letter.toUpperCase());

/**
 * The bar's controls in the contract's order: `in` → chips over the values, `range` → one slider, `eq` over values →
 * one select. An `eq` with no value list (the parcel's PNU) has no control: the parcel panel sets it. Nor has the
 * primary asset's type: a visitor looks for a factory, a warehouse or land, which the category says.
 */
export function filterControls(
  filters: readonly ListingFilterSpec[] = LISTING_FILTERS.filter(
    ({ name }) => !NO_VALUES_YET.has(name),
  ),
): FilterControl[] {
  return filters.flatMap((filter): FilterControl[] => {
    const { name, op, description } = filter;
    if (name === "asset_type") return [];
    if (op === "range" && filter.slider)
      return [
        {
          kind: "range",
          name,
          slider: filter.slider,
          integer: filter.type === "integer",
          description,
        },
      ];
    if ((op === "in" || op === "eq") && filter.values)
      return [
        {
          kind: op,
          name,
          values: filter.values,
          valueSchema: schemaName(name),
          labels: filter.labels,
          description,
        },
      ];
    return [];
  });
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
