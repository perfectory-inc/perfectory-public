import { beforeEach, expect, it, vi } from "vitest";
import { CAPITAL } from "@/lib/listings/asks";
import { changeFind } from "@/lib/listings/use-find";
import { boxOf, textOf } from "@/lib/map/in-sight";
import { followMap } from "@/lib/map/use-listing-map";
import { START as FIRST, useMapStore } from "@/stores/map";

vi.mock("@/lib/listings/use-find", () => ({ changeFind: vi.fn() }));

let settle = () => {};
let stop = () => {};
/** Whether we moved the map, not the visitor. */
const quiet = { current: false };
const at = { x: 127.123, y: 36.123 };
let zoom = 15;
const START = { lat: 36.123, lon: 127.123, zoom: 15 };
const container = document.createElement("div");
const follow = (start = START) => {
  const map = { getCenter: () => ({ ...at }), getZoom: () => zoom } as unknown as naver.maps.Map;
  stop = followMap(map, container, quiet, start, { current: true });
};
/** The map is as large as a screen: 1,000 by 800. */
const drawn = () =>
  vi
    .spyOn(HTMLElement.prototype, "getBoundingClientRect")
    .mockReturnValue(new DOMRect(0, 0, 1000, 800));
beforeEach(() => {
  vi.restoreAllMocks();
  vi.clearAllMocks();
  quiet.current = false;
  zoom = 15;
  useMapStore.setState({ me: null, spot: null, box: undefined });
  vi.stubGlobal("naver", {
    maps: {
      Event: {
        addListener: (_map: unknown, _event: string, told: () => void) => {
          settle = told;
        },
        removeListener: () => {},
      },
    },
  });
  Object.assign(at, { x: 127.123, y: 36.123 });
  follow();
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

it("keeps what the list asked for before the map came, whatever panel has opened since", () => {
  drawn();
  const [, ...edges] = textOf(boxOf(START, container)).split(",");
  const asked = ["127.1230", ...edges].join();
  useMapStore.setState({ box: asked });
  follow();
  settle();
  expect(useMapStore.getState().box).toBe(asked);
  expect(changeFind).not.toHaveBeenCalled();
  Object.assign(at, { x: 127.123 + 0.01 });
  settle();
  expect(useMapStore.getState().box).not.toBe(asked);
});

it("keeps the capital area's list until the visitor moves the map, whatever of it we bring to sight", () => {
  drawn();
  Object.assign(at, { x: FIRST.lon, y: FIRST.lat });
  useMapStore.setState({ box: CAPITAL });
  zoom = FIRST.zoom;
  follow(FIRST);
  settle();
  quiet.current = true;
  Object.assign(at, { x: FIRST.lon + 0.5 });
  settle();
  expect(useMapStore.getState().box).toBe(CAPITAL);
  Object.assign(at, { x: FIRST.lon + 0.51 });
  settle();
  expect(useMapStore.getState().box).not.toBe(CAPITAL);
});

it("leaves the capital area for what the visitor has searched for while the map was on its way", () => {
  drawn();
  useMapStore.setState({ box: CAPITAL });
  follow();
  settle();
  expect(useMapStore.getState().box).toBe(textOf(boxOf(START, container)));
});

it("asks anew where the list still shows another place, the one a visitor left", () => {
  drawn();
  useMapStore.setState({ box: textOf(boxOf({ ...START, lat: 36.2 }, container)) });
  follow();
  settle();
  expect(useMapStore.getState().box).toBe(textOf(boxOf(START, container)));
});

it("keeps the list through a move of ours, however often the map says it rests", () => {
  drawn();
  settle();
  const asked = useMapStore.getState().box;
  quiet.current = true;
  // Said again before the move begins.
  settle();
  Object.assign(at, { x: 127.123 + 0.01 });
  settle();
  settle();
  expect(useMapStore.getState().box).toBe(asked);
  Object.assign(at, { x: 127.123 + 0.02 });
  settle();
  expect(useMapStore.getState().box).not.toBe(asked);
});

it("stops without a word when Naver has refused the site and taken its program away", () => {
  vi.stubGlobal("naver", { maps: null });
  expect(stop).not.toThrow();
});
