import { afterEach, expect, it, vi } from "vitest";
import { faultOf, setupMapboxRuntime } from "@/lib/map/listing-map-runtime";

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function picture(width: number) {
  const image = document.createElement("img");
  Object.defineProperty(image, "naturalWidth", { value: width });
  return image;
}

/** What comes of a map that never gives the layers their place. */
async function withoutLayers(container: HTMLElement) {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", async () => new Response(null, { status: 404 }));
  const map = { getElement: () => container } as unknown as naver.maps.Map;
  const nothing = () => {};
  const failed = setupMapboxRuntime(map, [], () => false, nothing, nothing, nothing, nothing).catch(
    (error: unknown) => error,
  );
  await vi.runAllTimersAsync();
  return faultOf(await failed, container);
}

it("tells a map that hides its layers from one drawn with pictures on a weak device", async () => {
  const drawn = document.createElement("div");
  drawn.append(document.createElement("canvas"));
  expect(await withoutLayers(drawn)).toBe("map_layers_missing");
  const pictures = document.createElement("div");
  pictures.append(picture(256));
  expect(await withoutLayers(pictures)).toBe("map_raster_fallback");
});

it("does not blame the device of one whose map is on a slow way", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", async () => new Response(null, { status: 404 }));
  const element = document.createElement("div");
  element.append(picture(48));
  const map = { getElement: () => element, _mapbox: undefined as unknown };
  const ready = vi.fn();
  const failed = vi.fn();
  const nothing = () => {};
  void setupMapboxRuntime(
    map as unknown as naver.maps.Map,
    [],
    () => false,
    nothing,
    nothing,
    ready,
    nothing,
  ).catch(failed);
  await vi.advanceTimersByTimeAsync(20_000);
  expect(failed).not.toHaveBeenCalled();
  map._mapbox = { addSource: nothing, addLayer: nothing, getStyle: () => ({}) };
  await vi.advanceTimersByTimeAsync(1_000);
  expect(ready).toHaveBeenCalled();

  const never = document.createElement("div");
  never.append(picture(48));
  expect(await withoutLayers(never)).toBe("map_layers_missing");
});

it("calls every other failure a map that did not come up", () => {
  expect(faultOf(new Error("refused"), document.createElement("div"))).toBe("map_failed");
});

/** A map whose style is, or is not, there when it says it is not done loading. */
function building(style: { read: boolean }) {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", async () => new Response(null, { status: 404 }));
  const element = document.createElement("div");
  element.append(document.createElement("canvas"));
  const getStyle = () => (style.read ? {} : undefined);
  const mapbox = { addSource: vi.fn(), addLayer: vi.fn(), isStyleLoaded: () => false, getStyle };
  const map = { getElement: () => element, _mapbox: mapbox } as unknown as naver.maps.Map;
  const ready = vi.fn();
  const failed = vi.fn((error: unknown) => faultOf(error, element));
  const nothing = () => {};
  void setupMapboxRuntime(map, [], () => false, nothing, nothing, ready, nothing).catch(failed);
  return { mapbox, ready, failed };
}

it("puts nothing on a map whose style never came: it would throw", async () => {
  const { mapbox, ready, failed } = building({ read: false });
  await vi.advanceTimersByTimeAsync(10_000);
  expect(failed).toHaveReturnedWith("map_layers_missing");
  expect(ready).not.toHaveBeenCalled();
  expect(mapbox.addSource).not.toHaveBeenCalled();
});

it("goes on as soon as the style is there, without the tiles still on their way", async () => {
  const { ready } = building({ read: true });
  await vi.advanceTimersByTimeAsync(100);
  expect(ready).toHaveBeenCalled();
});

it("waits for as long as the tab is hidden, where no map gets on", async () => {
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  const style = { read: false };
  const { ready, failed } = building(style);
  await vi.advanceTimersByTimeAsync(60_000);
  expect(ready).not.toHaveBeenCalled();
  hidden.mockReturnValue(false);
  await vi.advanceTimersByTimeAsync(1_000);
  style.read = true;
  await vi.advanceTimersByTimeAsync(1_000);
  expect(ready).toHaveBeenCalled();
  expect(failed).not.toHaveBeenCalled();
});
