import { screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { NO_BUILDING } from "@/features/parcel/facts/buildings/price-query";
import { folds, PNU, parcel, renderFound, unfold } from "@/tests/parcel-panel";
import { press } from "@/tests/show";

const BUILDING = "00000000-0000-8000-8000-000000000003";
const fetchUnitPrices = vi.hoisted(() => vi.fn());
vi.mock("@/features/parcel/facts/buildings/unit-price", () => ({ fetchUnitPrices }));
beforeEach(() => {
  fetchUnitPrices.mockReset().mockResolvedValue(new Map());
});

const idOf = (ho: number) => `00000000-0000-8000-8000-${String(ho).padStart(12, "0")}`;
const unit = (ho: number, extra: object = {}) => ({
  id: idOf(ho),
  parcel_id: "00000000-0000-8000-8000-000000000002",
  building_id: BUILDING,
  building_name: "",
  dong_name: "",
  ho_name: `${ho}호`,
  floor_kind: "above_ground",
  floor_number: Math.floor(ho / 100),
  exclusive_area_m2: 84,
  usage_name: "공장",
  structure_name: "",
  ...extra,
});
const building = (units: object[], extra: object = {}) => ({
  id: BUILDING,
  register_pk: "99999-1",
  name: "",
  purpose: "공장",
  structure: "일반철골구조",
  total_area_m2: 1200,
  stories: 5,
  below_ground_floors: 1,
  built_year: 2001,
  approved_at: null,
  floors: [{ floor_kind: "rooftop", floor_number: 1 }],
  units,
  ...extra,
});
const price = (base_date: string, price_won: number) => ({ base_date, price_won });
const data = parcel({ legal_dong: { name: "가가시 나나구 다다동", lowest_name: "다다동" } });
const show = (which: string, buildings: object[], unlinked_units: object[] = []) =>
  renderFound(
    "building",
    `${PNU}-${which}`,
    { buildings: { buildings, unlinked_units } },
    { data },
  );

it("says what the register says of the building, and that no unit of it is registered", () => {
  show(BUILDING, [building([])]);
  expect(screen.getByText("가가시 나나구 다다동 12-3")).toBeVisible();
  expect(screen.getByRole("heading", { name: "공장" })).toBeVisible();
  expect(screen.getByText("지상 5층 · 지하 1층 · 옥탑")).toBeVisible();
  expect(screen.getByText("일반철골구조")).toBeVisible();
  expect(screen.getByText("등록된 호실이 없어요.")).toBeVisible();
  expect(fetchUnitPrices).not.toHaveBeenCalled();
});

it("lists its units by floor and number, and one floor's alone once chosen", async () => {
  show(BUILDING, [building([unit(201), unit(1002), unit(102), unit(101)])]);
  expect(folds().map(([name]) => name)).toEqual(["101호", "102호", "201호", "1002호"]);
  expect(folds()[0]?.[1]).toBe("1층 · 전용 84㎡");
  press(/층$/);
  (await screen.findByRole("option", { name: "1층" })).click();
  await waitFor(() => expect(folds()).toHaveLength(2));
  expect(screen.getByText("호실 2개")).toBeVisible();
});

it("shows twenty units at a time", () => {
  show(BUILDING, [building(Array.from({ length: 25 }, (_, at) => unit(101 + at)))]);
  expect(folds()).toHaveLength(20);
  press("5개 더 보기");
  expect(folds()).toHaveLength(25);
});

it("displays every reference-date price the unit price lane serves for the unit", async () => {
  fetchUnitPrices.mockResolvedValue(
    new Map([[idOf(101), [price("20100601", 35_000_000), price("20100101", 36_000_000)]]]),
  );
  show(BUILDING, [building([unit(101)])]);
  await waitFor(() => expect(folds()[0]?.[1]).toContain("공시 3,500만원"));
  expect(fetchUnitPrices).toHaveBeenCalledWith(PNU, BUILDING, expect.anything());
  unfold("101호");
  expect(screen.getByText("공시가격 2010.06.01")).toBeVisible();
  expect(screen.getByText("3,600만원")).toBeVisible();
});

it("shows the document's own prices when the lane fails or has none for the unit", async () => {
  fetchUnitPrices.mockRejectedValue(new Error("unit price edge fetch failed: 503"));
  show(BUILDING, [
    building([unit(101, { official_price_history: [price("20090101", 30_000_000)] })]),
  ]);
  await waitFor(() => expect(fetchUnitPrices).toHaveBeenCalled());
  expect(folds()[0]?.[1]).toContain("공시 3,000만원");
  expect(screen.queryByText("공시가격을 불러오지 못했어요")).toBeNull();
});

it("says the prices could not be loaded when the lane fails and the document has none", async () => {
  fetchUnitPrices.mockRejectedValue(new Error("unit price edge fetch failed: 503"));
  show(BUILDING, [building([unit(101)])]);
  expect(await screen.findByText("공시가격을 불러오지 못했어요")).toBeVisible();
});

it("shows the units whose building the register does not say, and asks their prices", async () => {
  show(
    "loose",
    [building([])],
    [unit(203, { building_id: null, floor_kind: "basement", floor_number: 2 })],
  );
  expect(screen.getByRole("region", { name: "동을 모르는 호실" })).toBeVisible();
  expect(folds()[0]?.[1]).toMatch(/^지하 2층/);
  await waitFor(() =>
    expect(fetchUnitPrices).toHaveBeenCalledWith(PNU, NO_BUILDING, expect.anything()),
  );
});

it("says a building the document no longer has is gone", () => {
  show("00000000-0000-8000-8000-000000000009", [building([])]);
  expect(screen.getByRole("region", { name: "건물" })).toHaveTextContent("없어요");
});
