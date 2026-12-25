import { SIDE_PANEL_ID } from "@gongzzang/ui";
import { moveToSee } from "@/lib/map/listing-points";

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
  const box = container.getBoundingClientRect();
  const panel = document.getElementById(SIDE_PANEL_ID);
  const seen = Math.min(box.width, (panel?.offsetLeft ?? box.right) - box.left);
  const projection = map.getProjection();
  const dot = projection.fromCoordToOffset(new naver.maps.LatLng(at.lat, at.lon));
  const now = map.getZoom();
  if (now >= zoom && !moveToSee(dot, seen, box.height)) return;
  // Half of what the panels cover, in pixels of the map as it is before it comes closer.
  const aside = (box.width - seen) / 2 / 2 ** Math.max(zoom - now, 0);
  const middle = projection.fromOffsetToCoord(new naver.maps.Point(dot.x + aside, dot.y));
  if (now >= zoom) map.panTo(middle);
  else map.morph(middle, zoom);
}
