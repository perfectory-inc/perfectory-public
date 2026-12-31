import type { Spot } from "@/lib/listings/address";
import { fromWorld, toWorld, worldAt } from "./mercator";

/** The part of the map no panel covers, in pixels from its top left. */
export interface InSight {
  readonly left: number;
  readonly width: number;
  readonly height: number;
}

/**
 * On a wide screen the panels stand on the map's left; on a phone a sheet leaves its lowest place (`.board__low`), and
 * one panel is the whole screen, which covers nothing the map can move from.
 */
export function inSight(container: HTMLElement): InSight {
  const box = container.getBoundingClientRect();
  const board = container.closest(".board");
  const slots = [...(board?.querySelectorAll(".board__slot") ?? [])];
  const covered = Math.max(
    0,
    ...slots.map((slot) => slot.getBoundingClientRect().right - box.left),
  );
  const left = covered < box.width ? covered : 0;
  const low = [...(board?.querySelectorAll(".board__low") ?? [])];
  const under = Math.max(0, ...low.map((sheet) => sheet.getBoundingClientRect().height));
  return { left, width: box.width - left, height: box.height - under };
}

export type Box = readonly [west: number, south: number, east: number, north: number];

/**
 * The box no panel covers of a map standing at `spot` in `container`. The map itself is not asked: the list asks for
 * what the map will show while the map is still on its way.
 */
export function boxOf({ lat, lon, zoom }: Spot, container: HTMLElement): Box {
  const { left, width, height } = inSight(container);
  const whole = container.getBoundingClientRect();
  const world = worldAt(zoom);
  const [right, down] = toWorld([lon, lat]);
  const at = (x: number, y: number) =>
    fromWorld([right + (x - whole.width / 2) / world, down + (y - whole.height / 2) / world]);
  return [...at(left, height), ...at(left + width, 0)];
}

/** Four digits, some ten metres: a map a hair away asks the same question. */
export const textOf = (box: Box) => box.map((edge) => edge.toFixed(4)).join(",");
