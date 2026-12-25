import { moveToSee } from "@/lib/map/listing-points";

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

/** Room between the outermost points and the edge of what is seen, in pixels. */
const EDGE = 64;

/** Moves the map so that every one of `points` is seen beside the panels over it, no closer than `closest`. */
export function fitToSight(
  map: naver.maps.Map,
  container: HTMLElement,
  points: readonly (readonly [lon: number, lat: number])[],
  closest: number,
): void {
  const { left, height } = inSight(container);
  const under = container.getBoundingClientRect().height - height;
  map.fitBounds(
    points.map(([lon, lat]) => new naver.maps.LatLng(lat, lon)),
    { top: EDGE, right: EDGE, bottom: under + EDGE, left: left + EDGE, maxZoom: closest },
  );
}

/**
 * Moves the map until `at` is seen beside the panels over it, and no farther off than `zoom`; a map that shows it so
 * already stays as it is. Whether it moved.
 */
export function bringToSight(
  map: naver.maps.Map,
  container: HTMLElement,
  at: { lat: number; lon: number },
  zoom = 0,
): boolean {
  const { left, width, height } = inSight(container);
  const box = container.getBoundingClientRect();
  const projection = map.getProjection();
  const dot = projection.fromCoordToOffset(new naver.maps.LatLng(at.lat, at.lon));
  const now = map.getZoom();
  if (now >= zoom && !moveToSee({ x: dot.x - left, y: dot.y }, width, height)) return false;
  // Half of what the panels cover, in pixels of the map as it is before it comes closer.
  const closer = 2 ** Math.max(zoom - now, 0);
  const aside = left / 2 / closer;
  const below = (box.height - height) / 2 / closer;
  const middle = projection.fromOffsetToCoord(new naver.maps.Point(dot.x - aside, dot.y + below));
  if (now >= zoom) map.panTo(middle);
  else map.morph(middle, zoom);
  return true;
}
