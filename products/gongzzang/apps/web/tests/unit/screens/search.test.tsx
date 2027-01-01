import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
// The box loads it once a lot is likely. Here it is loaded first, so that no test waits for code.
import "@/lib/parcels/parcel";
import { Search } from "@/screens/frame/search";
import { useMapStore } from "@/stores/map";
import { show, words } from "../../show";

const open = vi.hoisted(() => vi.fn());
const push = vi.hoisted(() => vi.fn());
vi.mock("next/navigation", () => ({
  usePathname: () => "/listings",
  useRouter: () => ({ push }),
}));
vi.mock("@/lib/panel/use-panel-stack", () => ({ usePanelStack: () => ({ open }) }));
vi.mock("@/screens/find/parcel-panel", () => ({ default: () => null }));
afterEach(() => vi.unstubAllGlobals());

it("땅을 못 찾은 공장은 지도를 움직이지 않고 등록부에 적힌 것만 보여요", async () => {
  const register = { address: "가상도 가상시 가상로 1", complex_name: null, products: "합판" };
  const hit = {
    name_id: "factory:1",
    name: "가상목재",
    display_name: "가상목재 · 가상도 가상시 가상로 1",
    place_id: null,
    lat: null,
    lon: null,
    register,
  };
  vi.stubGlobal("fetch", async () =>
    Response.json({ lots: [], ended_lots: [], groups: [{ kind: "factory", hits: [hit] }] }),
  );
  const before = useMapStore.getState();
  show(<Search />);
  const box = screen.getByRole("combobox");
  act(() => box.focus());
  fireEvent.change(box, { target: { value: "가상목재" } });
  fireEvent.click(await screen.findByRole("option", { name: /가상목재/ }));
  const opened = await screen.findByRole("dialog", { name: "가상목재" });
  expect(opened.textContent).toContain("지도 위치를 찾지 못했어요");
  expect(opened.textContent).toContain("주소가상도 가상시 가상로 1생산품합판");
  expect(opened.textContent).not.toContain("산업단지");
  expect(open).not.toHaveBeenCalled();
  expect(push).not.toHaveBeenCalled();
  expect(useMapStore.getState()).toBe(before);
});

it("찾지 못했으면 찾은 곳이 없다고 하지 않고 지금은 찾을 수 없다고 말해요", async () => {
  vi.stubGlobal("fetch", async () => new Response(null, { status: 503 }));
  show(<Search />);
  const box = screen.getByRole("combobox");
  act(() => box.focus());
  fireEvent.change(box, { target: { value: "가상동" } });
  expect(await screen.findByText(words.frame.search.failed)).toBeTruthy();
  expect(screen.queryByText(words.frame.search.empty)).toBeNull();
});

it("적은 주소의 땅이 맨 위에 있고, 문서는 미리 받아 두고, 고르지 않고 Enter 를 치면 그 땅이 열려요", async () => {
  const named = (kind: string, name: string) => ({
    kind,
    hits: [{ name_id: `${kind}:1`, name, display_name: name }],
  });
  const lot = (dong: number, label: string, matched: string) => ({
    pnu: `999990000${dong}100010002`,
    place_id: `00000000-0000-5000-8000-00000000000${dong}`,
    label,
    matched,
  });
  const asked = vi.fn(async (_address: string) =>
    Response.json({
      query: "가상동 1-2",
      groups: [named("complex", "가상일반산업단지"), named("region", "가상시 가상동")],
      lots: [lot(1, "가상시 가상동 1-2", "exact"), lot(2, "가상시 나상동 1-2", "similar")],
      ended_lots: [],
    }),
  );
  vi.stubGlobal("fetch", asked);
  show(<Search />);
  const box = screen.getByRole("combobox");
  act(() => box.focus());
  fireEvent.change(box, { target: { value: "가상동 1-2" } });
  await screen.findByRole("option", { name: "가상시 가상동 1-2" });
  expect(screen.getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
    "가상시 가상동 1-2",
    "가상일반산업단지",
    "가상시 가상동",
    "가상시 나상동 1-2",
  ]);
  const lands = () =>
    asked.mock.calls
      .map(([address]) => String(address))
      .filter((at) => at.includes("/v1/parcels/"));
  await waitFor(() => expect(lands()).toHaveLength(1));
  // By the name its panel will ask by.
  expect(lands()[0]).toMatch(/\/00000000-0000-5000-8000-000000000001$/);
  expect(open).not.toHaveBeenCalled();
  fireEvent.keyDown(box, { key: "Enter" });
  expect(open).toHaveBeenCalledWith({
    kind: "parcel",
    id: "00000000-0000-5000-8000-000000000001",
    view: "summary",
  });
});

it("이름을 꼭 맞게 적은 묶음이 먼저이고, 그 안에서도 꼭 맞는 이름이 먼저예요", async () => {
  const hits = (kind: string, ...names: [string, string][]) => ({
    kind,
    hits: names.map(([name, matched]) => ({
      name_id: `${kind}:${name}`,
      name,
      display_name: name,
      matched,
    })),
  });
  vi.stubGlobal("fetch", async () =>
    Response.json({
      query: "가상동",
      groups: [
        hits("complex", ["나가상일반산업단지", "similar"]),
        hits("region", ["다가상동", "similar"], ["가상동", "exact"]),
        hits("factory", ["가상동", "exact"]),
      ],
      lots: [],
      ended_lots: [],
    }),
  );
  show(<Search />);
  const box = screen.getByRole("combobox");
  act(() => box.focus());
  fireEvent.change(box, { target: { value: "가상동" } });
  await screen.findByRole("option", { name: "나가상일반산업단지" });
  expect(screen.getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
    "가상동",
    "다가상동",
    "가상동",
    "나가상일반산업단지",
  ]);
});
