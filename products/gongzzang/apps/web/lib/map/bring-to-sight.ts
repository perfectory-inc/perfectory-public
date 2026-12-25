import { moveToSee } from "@/lib/map/listing-points";

/** How much of the map's left the panels on it cover, in pixels; none where one panel is the whole screen. */
export function coveredLeft(container: HTMLElement): number {
  const box = container.getBoundingClientRect();
  const slots = container.closest(".board")?.querySelectorAll(".board__slot") ?? [];
  const ends = [...slots].map((slot) => slot.getBoundingClientRect().right - box.left);
  const covered = Math.max(0, ...ends);
  return covered < box.width ? covered : 0;
}

/**
 * Moves the map until `at` is seen beside the panels over it, and no farther off than `zoom`; a map that shows it so
 * already stays as it is.
 */
export function bringToSight(
  map: naver.maps.Map,
  container: HTMLElement,
  at: { lat: number; lon: number },
  zoom = 0,
): void {
  const { width, height } = container.getBoundingClientRect();
  const covered = coveredLeft(container);
  const projection = map.getProjection();
  const dot = projection.fromCoordToOffset(new naver.maps.LatLng(at.lat, at.lon));
  const now = map.getZoom();
  if (now >= zoom && !moveToSee({ x: dot.x - covered, y: dot.y }, width - covered, height)) return;
  // Half of what the panels cover, in pixels of the map as it is before it comes closer.
  const aside = covered / 2 / 2 ** Math.max(zoom - now, 0);
  const middle = projection.fromOffsetToCoord(new naver.maps.Point(dot.x - aside, dot.y));
  if (now >= zoom) map.panTo(middle);
  else map.morph(middle, zoom);
}
