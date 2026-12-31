import { afterEach, expect, it, vi } from "vitest";
import { boxOf, textOf } from "@/lib/map/in-sight";

const rect = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect");
afterEach(() => document.body.replaceChildren());

/** The map of a board, `size` pixels each way, with a panel that covers so many of them from its left. */
function ground(size: number, covered: number): HTMLElement {
  document.body.innerHTML =
    '<main class="board"><div class="board__behind"></div><div class="board__slot"></div></main>';
  rect.mockImplementation(function (this: HTMLElement) {
    return new DOMRect(0, 0, this.className === "board__slot" ? covered : size, size);
  });
  return document.querySelector(".board__behind") as HTMLElement;
}

it("knows what a map will show from where it stands and how large it is", () => {
  // At zoom 0 the map draws the whole world 512 pixels wide.
  const world = boxOf({ lat: 0, lon: 0, zoom: 0 }, ground(512, 0));
  expect(textOf(world)).toBe("-180.0000,-85.0511,180.0000,85.0511");
  const near = boxOf({ lat: 36.123, lon: 127.123, zoom: 15 }, ground(512, 0));
  expect(near[2] - near[0]).toBeCloseTo(360 / 2 ** 15, 10);
  expect((near[2] + near[0]) / 2).toBeCloseTo(127.123, 10);
});

it("leaves out what the panels cover", () => {
  expect(boxOf({ lat: 0, lon: 0, zoom: 0 }, ground(512, 256))[0]).toBeCloseTo(0, 10);
});
