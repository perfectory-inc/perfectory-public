import { expect, it, vi } from "vitest";
import { fitToSight } from "@/lib/map/bring-to-sight";

it("shows every point beside the panels over the map, and no closer than asked", () => {
  vi.stubGlobal("naver", {
    maps: {
      LatLng: class {
        constructor(
          readonly lat: number,
          readonly lon: number,
        ) {}
      },
    },
  });
  document.body.innerHTML = `<div class="board"><div id="map"></div><div class="board__slot"></div></div>`;
  const [map, slot] = ["#map", ".board__slot"].map((each) => document.querySelector(each));
  const box = (left: number, width: number) => () => new DOMRect(left, 0, width, 800);
  Object.assign(map as Element, { getBoundingClientRect: box(140, 1300) });
  Object.assign(slot as Element, { getBoundingClientRect: box(140, 430) });
  const fitBounds = vi.fn();
  const points = [
    [127.123, 36.123],
    [127.1236, 36.1234],
  ] as const;
  fitToSight({ fitBounds } as unknown as naver.maps.Map, map as HTMLElement, points, 15);
  expect(fitBounds).toHaveBeenCalledWith(
    points.map(([lon, lat]) => ({ lat, lon })),
    { top: 64, right: 64, bottom: 64, left: 430 + 64, maxZoom: 15 },
  );
});
