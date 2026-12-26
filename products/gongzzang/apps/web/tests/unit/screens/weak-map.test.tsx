import { screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { Fault } from "@/lib/fault-line";
import { useListingMap } from "@/lib/map/use-listing-map";
import ListingMap from "@/screens/find/listing-map";
import { show } from "@/tests/show";

vi.mock("@/lib/listings/use-find", () => ({ useFind: () => ({}) }));
vi.mock("@/lib/map/use-listing-map", () => ({ useListingMap: vi.fn() }));
vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({ stack: { v: 1, entries: [] }, open: vi.fn() }),
}));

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
