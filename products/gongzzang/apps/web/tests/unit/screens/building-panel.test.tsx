import { cleanup, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { NO_BUILDING } from "@/features/parcel/facts/buildings/price-query";
import { folds, PNU, parcel, renderFound, renderParcel, unfold } from "@/tests/parcel-panel";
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
const dong = "가가시 나나구 다다동";
const show = (which: string, buildings: object[], unlinked_units: object[] = []) =>
  renderFound(
    "building",
    `${PNU}-${which}`,
    { buildings: { buildings, unlinked_units } },
    { dong },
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

it("says the day, the height and the elevators where the register states them, and no line where not", () => {
  const beside = (name: string) =>
    screen.queryAllByText(name).map((one) => one.nextElementSibling?.textContent);
  show(BUILDING, [
    building([], {
      approved_at: "2001-03-04",
      is_annex: true,
      height_m: 9.5,
      passenger_elevator_count: 2,
      emergency_elevator_count: 1,
    }),
  ]);
  expect(beside("사용승인")).toEqual(["2001.03.04", "2001.03.04"]);
  expect(["구분", "높이", "승강기"].flatMap(beside)).toEqual([
    "부속건축물",
    "9.5m",
    "승용 2대 · 비상용 1대",
  ]);
  cleanup();
  show(BUILDING, [building([])]);
  expect(beside("사용승인")).toEqual(["2001년", "2001년"]);
  expect(["구분", "높이", "승강기"].flatMap(beside)).toEqual([]);
});

it("gives each sewage facility the register states a line of its own", () => {
  const facility = (
    method_name: string | null,
    capacity_persons: number | null,
    m3: number | null,
  ) => ({
    method_name,
    capacity_persons,
    capacity_m3: m3,
  });
  show(BUILDING, [
    building([], {
      sewage_facilities: [
        facility("부패탱크방법", 1200, 12.5),
        facility("장기폭기방법", null, null),
        facility(null, 50, null),
      ],
    }),
  ]);
  expect(screen.getByText("오수 처리").nextElementSibling?.textContent).toBe(
    "부패탱크방법 · 1,200명분 · 용량 12.5㎥\n장기폭기방법\n50명분",
  );
});

it.each([[undefined], [[]]])(
  "has no sewage line where the register states none (%j)",
  (sewage_facilities) => {
    show(BUILDING, [building([], { sewage_facilities })]);
    expect(screen.queryByText("오수 처리")).toBeNull();
  },
);

it("lists its units by floor and number, and one floor's alone once chosen", async () => {
  show(BUILDING, [building([unit(201), unit(1002), unit(102), unit(101)])]);
  expect(folds().map(([name]) => name)).toEqual(["101호", "102호", "201호", "1002호"]);
  expect(folds()[0]?.[1]).toBe("1층 · 전용 84㎡");
  press(/층$/);
  (await screen.findByRole("option", { name: "1층" })).click();
  await waitFor(() => expect(folds()).toHaveLength(2));
  expect(screen.getByText("호실 2개")).toBeVisible();
});

it("calls a unit without a number by its building's name alone", () => {
  const nowhere = { floor_kind: null, floor_number: null, exclusive_area_m2: null };
  show(BUILDING, [
    building([
      unit(1, { ho_name: "", dong_name: "경비실1", ...nowhere }),
      unit(101, { dong_name: "상가동", ...nowhere }),
    ]),
  ]);
  expect(folds()).toEqual([
    ["경비실1", ""],
    ["상가동 101호", "층 정보 없음"],
  ]);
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
  await waitFor(() => expect(folds()[0]?.[1]).toContain("공시 3,500만"));
  expect(fetchUnitPrices).toHaveBeenCalledWith(PNU, BUILDING, expect.anything());
  unfold("101호");
  expect(screen.getByText("공시가격 2010.06.01")).toBeVisible();
  expect(screen.getByText("3,600만")).toBeVisible();
});

it("shows the document's own prices when the lane fails or has none for the unit", async () => {
  fetchUnitPrices.mockRejectedValue(new Error("unit price edge fetch failed: 503"));
  show(BUILDING, [
    building([unit(101, { official_price_history: [price("20090101", 30_000_000)] })]),
  ]);
  await waitFor(() => expect(fetchUnitPrices).toHaveBeenCalled());
  expect(folds()[0]?.[1]).toContain("공시 3,000만");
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

it("says a building the document no longer has is gone, once it knows the land stands", async () => {
  show("00000000-0000-8000-8000-000000000009", [building([])]);
  const panel = screen.getByRole("region", { name: "건물" });
  expect(panel).not.toHaveTextContent("없어요");
  await waitFor(() => expect(panel).toHaveTextContent("없어요"));
});

it("lists buildings of one purpose by the names the register gives them", () => {
  const second = { id: idOf(2), purpose: "공동주택", name: "" };
  renderParcel(parcel(), {
    buildings: {
      buildings: [building([], { purpose: "공동주택", name: "907동" }), building([], second)],
      unlinked_units: [],
    },
  });
  unfold("건물");
  const rows = screen.getAllByText(/일반철골구조/).map((note) => note.closest("button"));
  expect(rows.map((row) => row?.textContent)).toEqual([
    expect.stringMatching(/^907동공동주택 · 일반철골구조/),
    expect.stringMatching(/^공동주택일반철골구조/),
  ]);
});
