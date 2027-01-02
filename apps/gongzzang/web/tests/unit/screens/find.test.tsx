import { fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { fetchListingCount, fetchListingPage } from "@/lib/listings/platform";
import { Find } from "@/screens/find/find";
import { useMapStore } from "@/stores/map";
import { show } from "@/tests/show";

const params = vi.hoisted(() => new URLSearchParams());
vi.mock("next/navigation", () => ({
  usePathname: () => "/listings",
  useSearchParams: () => params,
  useRouter: () => ({ push: () => {} }),
}));
vi.mock("@/lib/listings/platform", async (original) => ({
  ...(await original<typeof import("@/lib/listings/platform")>()),
  fetchListingPage: vi.fn(async () => ({ items: [], next_page_token: null })),
  fetchListingCount: vi.fn(async () => ({ count: 0, more: false, locked_count: 0 })),
}));
// 지도의 프로그램은 아직 오는 중이에요.
vi.mock("@/screens/frame/map-board", () => ({ MapArea: () => null }));
vi.mock("@/screens/find/opened", () => ({ Opened: () => <p>열린 판</p> }));

beforeEach(() => {
  vi.clearAllMocks();
  for (const name of [...params.keys()]) params.delete(name);
  params.set("map", "36.123,127.123,15");
  useMapStore.setState({ box: undefined, spot: null });
});

it("asks for the listings where the map will stand, without waiting for the map", async () => {
  show(<Find />);
  await waitFor(() => expect(fetchListingPage).toHaveBeenCalled());
  const box = "127.1230,36.1230,127.1230,36.1230";
  expect(vi.mocked(fetchListingPage).mock.lastCall?.[0]).toMatchObject({ box });
  expect(vi.mocked(fetchListingCount).mock.lastCall?.[0]).toMatchObject({ box });
});

it("waits for the map where the address opens a panel, for the map goes to what it is of", async () => {
  params.set("p", "parcel:9999900000100120003.summary");
  show(<Find />);
  expect(await screen.findByText("열린 판")).toBeTruthy();
  expect(fetchListingPage).not.toHaveBeenCalled();
});

it("shows at once what it showed before the visitor left, whatever panel the address opens", async () => {
  params.set("p", "parcel:9999900000100120003.summary");
  useMapStore.setState({ box: "127.1230,36.1230,127.1239,36.1239" });
  show(<Find />);
  await waitFor(() => expect(fetchListingPage).toHaveBeenCalled());
  const { box } = useMapStore.getState();
  expect(vi.mocked(fetchListingPage).mock.lastCall?.[0]).toMatchObject({ box });
});

it("closes the panel beside the list together with the list", async () => {
  params.set("p", "parcel:9999900000100120003.summary");
  window.history.replaceState(null, "", `/listings?${params}`);
  show(<Find />);
  expect(await screen.findByText("열린 판")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "닫기" }));
  const now = new URLSearchParams(window.location.search);
  expect([now.get("p"), now.get("map")]).toEqual([null, "36.123,127.123,15"]);
});

it("goes on with everywhere's listings where no map can be drawn", async () => {
  useMapStore.setState({ box: null });
  show(<Find />);
  await waitFor(() => expect(fetchListingPage).toHaveBeenCalled());
  expect(vi.mocked(fetchListingPage).mock.lastCall?.[0]).not.toHaveProperty("box");
});
