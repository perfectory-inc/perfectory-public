import { cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Fault } from "@/lib/fault-line";
import { useListingMap } from "@/lib/map/use-listing-map";
import ListingMap from "@/screens/find/listing-map";
import { useMapStore } from "@/stores/map";
import { show } from "@/tests/show";

vi.mock("@/lib/listings/use-find", () => ({ useFind: () => ({}) }));
vi.mock("@/lib/map/use-listing-map", () => ({ useListingMap: vi.fn() }));
vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({ stack: { v: 1, entries: [] }, open: vi.fn() }),
}));

afterEach(cleanup);

const failing = (failed: Fault) => {
  vi.mocked(useListingMap).mockReturnValue({ container: { current: null }, drawn: null, failed });
  show(<ListingMap mapKey="key" />);
};

it("tells a browser that cannot draw the listings what helps, not to try again", () => {
  failing("map_raster_fallback");
  expect(screen.getByText("이 브라우저에서는 지도에 매물을 표시할 수 없어요")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "다시 불러오기" })).toBeNull();
});

it("offers to load again a map that did not come", () => {
  failing("map_failed");
  expect(screen.getByRole("button", { name: "다시 불러오기" })).toBeTruthy();
});

it("keeps the screen when the map throws while it is drawn, and makes a new one when asked", () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const beacon = vi.spyOn(navigator, "sendBeacon").mockReturnValue(true);
  useMapStore.setState({ box: "1,2,3,4" });
  vi.mocked(useListingMap).mockImplementation(() => {
    throw new Error("Style is not done loading");
  });
  show(<ListingMap mapKey="key">조건의 칩</ListingMap>);
  expect(screen.getByText("조건의 칩")).toBeTruthy();
  expect(useMapStore.getState().box).toBeNull();
  expect(JSON.parse(String(beacon.mock.calls[0]?.[1])).kind).toBe("map_failed");

  vi.mocked(useListingMap).mockReturnValue({
    container: { current: null },
    drawn: null,
    failed: null,
  });
  fireEvent.click(screen.getByRole("button", { name: "다시 불러오기" }));
  expect(screen.queryByRole("button", { name: "다시 불러오기" })).toBeNull();
  expect(screen.getByText("조건의 칩")).toBeTruthy();
});
