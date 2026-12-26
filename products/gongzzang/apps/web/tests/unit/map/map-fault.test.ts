import { afterEach, expect, it, vi } from "vitest";
import { faultOf, setupMapboxRuntime } from "@/lib/map/listing-map-runtime";

afterEach(() => vi.useRealTimers());

/** What comes of a map that never gives the layers their place. */
async function withoutLayers(container: HTMLElement) {
  vi.useFakeTimers();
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
  pictures.append(document.createElement("img"));
  expect(await withoutLayers(pictures)).toBe("map_raster_fallback");
});

it("calls every other failure a map that did not come up", () => {
  expect(faultOf(new Error("refused"), document.createElement("div"))).toBe("map_failed");
});
