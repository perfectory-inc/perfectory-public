import { act, fireEvent, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Search } from "@/screens/frame/search";
import { useMapStore } from "@/stores/map";
import { show } from "../../show";

const open = vi.hoisted(() => vi.fn());
const push = vi.hoisted(() => vi.fn());
vi.mock("next/navigation", () => ({
  usePathname: () => "/listings",
  useRouter: () => ({ push }),
}));
vi.mock("@/lib/panel/use-panel-stack", () => ({ usePanelStack: () => ({ open }) }));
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
    Response.json({ lots: [], groups: [{ kind: "factory", hits: [hit] }] }),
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

const [NOW, WAS] = ["9999900000100120003", "9999900000100070000"];
const lot = (more: object) => ({ place_id: "p1", label: "다다동 12-3", matched: "exact", ...more });

/** `다다동 7` 을 쳐서 이렇게 답을 받았을 때, 고를 것들. */
async function typed(answer: object): Promise<HTMLElement[]> {
  vi.stubGlobal("fetch", async () => Response.json({ groups: [], ...answer }));
  open.mockClear();
  show(<Search />);
  const box = screen.getByRole("combobox");
  act(() => box.focus());
  fireEvent.change(box, { target: { value: "다다동 7" } });
  await expect.poll(() => screen.queryByText("찾고 있어요")).toBeNull();
  return screen.queryAllByRole("option");
}
const parcelOf = (id: string) => ({ kind: "parcel", id, view: "summary" });

it("옛 지번을 치면 지금 지번 아래에 옛 지번을 적고, 옛 번호로 열어 판이 바뀐 것을 말하게 해요", async () => {
  const [row] = await typed({ lots: [lot({ pnu: NOW, was: WAS })] });
  expect(row).toHaveTextContent("다다동 12-3옛 지번 7");
  if (row) fireEvent.click(row);
  await expect.poll(() => open.mock.calls).toEqual([[parcelOf(WAS)]]);
});

it("동의 번호만 바뀐 땅에는 옛 지번을 말하지 않아요", async () => {
  const [row] = await typed({ lots: [lot({ pnu: NOW, was: `9999900001${NOW.slice(10)}` })] });
  expect(row).toHaveTextContent(/^다다동 12-3$/);
  if (row) fireEvent.click(row);
  await expect.poll(() => open.mock.calls).toEqual([[parcelOf(NOW)]]);
});

it("끝난 땅의 지번을 치면 지금은 없는 지번이라고 말해요", async () => {
  const [row] = await typed({ lots: [], ended_lots: [lot({ pnu: WAS, label: "다다동 7" })] });
  expect(row).toHaveTextContent("다다동 7지금은 없는 지번이에요");
  if (row) fireEvent.click(row);
  await expect.poll(() => open.mock.calls).toEqual([[parcelOf(WAS)]]);
});

it("답에 새 칸이 없는 서버에서는 찾은 곳이 없다고 해요", async () => {
  const rows = await typed({ lots: [] });
  expect(rows.map((row) => row.textContent)).toEqual([expect.stringMatching(/^찾은 곳이 없어요/)]);
});
