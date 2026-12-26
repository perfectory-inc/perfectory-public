import { beforeEach, expect, it, vi } from "vitest";
import { changeFind } from "@/lib/listings/use-find";
import { followMap } from "@/lib/map/use-listing-map";
import { useMapStore } from "@/stores/map";

vi.mock("@/lib/listings/use-find", () => ({ changeFind: vi.fn() }));

let settle = () => {};
const at = { x: 127.123, y: 36.123 };
beforeEach(() => {
  vi.clearAllMocks();
  useMapStore.setState({ me: null, spot: null, box: undefined });
  vi.stubGlobal("naver", {
    maps: {
      Point: class {},
      Event: {
        addListener: (_map: unknown, _event: string, told: () => void) => {
          settle = told;
        },
        removeListener: () => {},
      },
    },
  });
  Object.assign(at, { x: 127.123, y: 36.123 });
  const map = {
    getCenter: () => ({ ...at }),
    getZoom: () => 15,
    getProjection: () => ({ fromOffsetToCoord: () => ({ ...at }) }),
  } as unknown as naver.maps.Map;
  followMap(
    map,
    document.createElement("div"),
    { current: false },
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
