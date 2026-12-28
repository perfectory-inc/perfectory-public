import { beforeEach, expect, it, vi } from "vitest";
import { changeFind } from "@/lib/listings/use-find";
import { followMap } from "@/lib/map/use-listing-map";
import { useMapStore } from "@/stores/map";

vi.mock("@/lib/listings/use-find", () => ({ changeFind: vi.fn() }));

let settle = () => {};
let stop = () => {};
/** Whether we moved the map, not the visitor. */
const quiet = { current: false };
const at = { x: 127.123, y: 36.123 };
/** Where the corner of the map stands in its own offsets: a map of pictures leaves it behind in a drag. */
const corner = { x: 0, y: 0 };
class Point {
  constructor(
    readonly x: number,
    readonly y: number,
  ) {}
}
beforeEach(() => {
  vi.clearAllMocks();
  quiet.current = false;
  useMapStore.setState({ me: null, spot: null, box: undefined });
  vi.stubGlobal("naver", {
    maps: {
      Point,
      LatLng: class {},
      Event: {
        addListener: (_map: unknown, _event: string, told: () => void) => {
          settle = told;
        },
        removeListener: () => {},
      },
    },
  });
  Object.assign(at, { x: 127.123, y: 36.123 });
  Object.assign(corner, { x: 0, y: 0 });
  const map = {
    getCenter: () => ({ ...at }),
    getZoom: () => 15,
    getBounds: () => ({ north: () => at.y, west: () => at.x }),
    getProjection: () => ({
      fromCoordToOffset: () => ({ ...corner }),
      fromOffsetToCoord: ({ x, y }: Point) => ({
        x: at.x + (x - corner.x) / 1000,
        y: at.y - (y - corner.y) / 1000,
      }),
    }),
  } as unknown as naver.maps.Map;
  stop = followMap(
    map,
    document.createElement("div"),
    quiet,
    { lat: 36.123, lon: 127.123, zoom: 15 },
    { current: true },
  );
});

it("writes where the visitor moved the map into the address", () => {
  Object.assign(at, { x: 127.1236 });
  settle();
  expect(changeFind).toHaveBeenLastCalledWith({ spot: { lat: 36.123, lon: 127.1236, zoom: 15 } });
});

it("keeps where the visitor stands out of the address, which people send to each other", () => {
  useMapStore.setState({ me: { lat: 36.123, lon: 127.1238 } });
  Object.assign(at, { x: 127.1238 });
  settle();
  expect(changeFind).not.toHaveBeenCalled();
  expect(useMapStore.getState().spot).toMatchObject({ lon: 127.1238 });
});

it("asks for the listings in sight once the map rests, not before", () => {
  expect(useMapStore.getState().box).toBeUndefined();
  settle();
  expect(useMapStore.getState().box).toBe("127.1230,36.1230,127.1230,36.1230");
});

it("keeps the list through a move of ours, however often the map says it rests", () => {
  const box = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect");
  box.mockReturnValue(new DOMRect(0, 0, 1000, 800));
  settle();
  const asked = useMapStore.getState().box;
  quiet.current = true;
  // Said again before the move begins.
  settle();
  Object.assign(at, { x: 127.123 + 0.2 });
  settle();
  settle();
  expect(useMapStore.getState().box).toBe(asked);
  Object.assign(at, { x: 127.123 + 0.3 });
  settle();
  expect(useMapStore.getState().box).not.toBe(asked);
  box.mockRestore();
});

it("counts from the corner the map shows, wherever a drag left its offsets", () => {
  Object.assign(at, { x: 127.1235 });
  Object.assign(corner, { x: 160, y: 40 });
  settle();
  expect(useMapStore.getState().box).toBe("127.1235,36.1230,127.1235,36.1230");
});

it("stops without a word when Naver has refused the site and taken its program away", () => {
  vi.stubGlobal("naver", { maps: null });
  expect(stop).not.toThrow();
});
