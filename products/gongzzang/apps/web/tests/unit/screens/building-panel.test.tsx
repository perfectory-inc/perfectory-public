import { cleanup, screen, waitFor } from "@testing-library/react";
import { expect, it } from "vitest";
import type { Unit } from "@/lib/parcels/parcel";
import { folds, renderFound, renderParcel, unfold } from "@/tests/parcel-panel";
import { parcel, type Said, type Some, unitsOf } from "@/tests/parcels";
import { press } from "@/tests/show";

const BUILDING = "99999-1";
const idOf = (ho: number) => `00000000-0000-8000-8000-${String(ho).padStart(12, "0")}`;
const unit = (ho: number, extra: Some<Unit> = {}): Some<Unit> => ({
  id: idOf(ho),
  register_pk: BUILDING,
  ho_name: `${ho}호`,
  floor_kind: "above_ground",
  floor_number: Math.floor(ho / 100),
  exclusive_area_m2: 84,
  usage_name: "공장",
  ...extra,
});
type Buildings = Exclude<NonNullable<Said["buildings"]>, string>;
type Building = NonNullable<Buildings["buildings"]>[number];
const building = (extra: Building = {}): Building => ({
  register_pk: BUILDING,
  purpose_name: "공장",
  structure_name: "일반철골구조",
  floor_area_m2: 1200,
  stories: 5,
  below_ground_floors: 1,
  built_year: 2001,
  unit_count: 0,
  floors: [{ floor_kind: "rooftop", floor_number: 1 }],
  ...extra,
});
const landWith = (...buildings: Building[]) =>
  parcel(
    { buildings: { buildings, unlinked_unit_count: 0 } },
    { address: { region: "가가시 나나구 다다동" } },
  );
type Beside = NonNullable<Parameters<typeof renderFound>[3]>;
const show = (units: Some<Unit>[] = [], of: Building = {}, beside: Beside = {}) =>
  renderFound("building", landWith(building(of)), BUILDING, { units: unitsOf(units), ...beside });
/** What the prices are answered with, and what was asked for them. */
const prices = (answer: () => Response) => {
  const asked: string[] = [];
  const fetcher = async (url: string) => {
    if (!url.includes("/unit-prices")) return new Response(null, { status: 404 });
    asked.push(new URL(url, "http://x").search);
    return answer();
  };
  return { asked, fetcher };
};

it("says what the register says of the building, and that no unit of it is registered", () => {
  const { asked, fetcher } = prices(() => new Response(null, { status: 503 }));
  show([], {}, { fetcher });
  expect(screen.getByText("가가시 나나구 다다동 12-3")).toBeVisible();
  expect(screen.getByRole("heading", { name: "공장" })).toBeVisible();
  expect(screen.getByText("지상 5층 · 지하 1층 · 옥탑")).toBeVisible();
  expect(screen.getByText("일반철골구조")).toBeVisible();
  expect(screen.getByText("등록된 호실이 없어요.")).toBeVisible();
  expect(asked).toEqual([]);
});

it("says the day, the height and the elevators where the register states them, and no line where not", () => {
  const beside = (name: string) =>
    screen.queryAllByText(name).map((one) => one.nextElementSibling?.textContent);
  show([], {
    approval_date: "2001-03-04",
    is_annex: true,
    height_m: 9.5,
    passenger_elevator_count: 2,
    emergency_elevator_count: 1,
  });
  expect(beside("사용승인")).toEqual(["2001.03.04", "2001.03.04"]);
  expect(["구분", "높이", "승강기"].flatMap(beside)).toEqual([
    "부속건축물",
    "9.5m",
    "승용 2대 · 비상용 1대",
  ]);
  cleanup();
  show();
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
  show([], {
    sewage_facilities: [
      facility("부패탱크방법", 1200, 12.5),
      facility("장기폭기방법", null, null),
      facility(null, 50, null),
    ],
  });
  expect(screen.getByText("오수 처리").nextElementSibling?.textContent).toBe(
    "부패탱크방법 · 1,200명분 · 용량 12.5㎥\n장기폭기방법\n50명분",
  );
});

it("has no sewage line where the register states none", () => {
  show();
  expect(screen.queryByText("오수 처리")).toBeNull();
});

it("lists its units as they came, and one floor's alone once chosen", async () => {
  show([unit(101), unit(102), unit(201), unit(1002), unit(301, { register_pk: "99999-2" })]);
  expect(folds().map(([name]) => name)).toEqual(["101호", "102호", "201호", "1002호"]);
  expect(folds()[0]?.[1]).toBe("1층 · 전용 84㎡");
  press(/층$/);
  (await screen.findByRole("option", { name: "1층" })).click();
  await waitFor(() => expect(folds()).toHaveLength(2));
  expect(screen.getByText("호실 2개")).toBeVisible();
});

it("calls a unit without a number by its building's name alone", () => {
  const nowhere = { floor_kind: null, floor_number: null, exclusive_area_m2: null };
  show([
    unit(1, { ho_name: null, dong_name: "경비실1", ...nowhere }),
    unit(101, { dong_name: "상가동", ...nowhere }),
  ]);
  expect(folds()).toEqual([
    ["경비실1", ""],
    ["상가동 101호", "층 정보 없음"],
  ]);
});

it("shows twenty units at a time", () => {
  show(Array.from({ length: 25 }, (_, at) => unit(101 + at)));
  expect(folds()).toHaveLength(20);
  press("5개 더 보기");
  expect(folds()).toHaveLength(25);
});

it("shows the official price of every day one was set, asked for the building's units at once", async () => {
  const history = [
    { base_date: "2010-06-01", price_won: 35_000_000 },
    { base_date: "2010-01-01", price_won: 36_000_000 },
  ];
  const units = [{ id: idOf(101), official_price_history: history }];
  const { asked, fetcher } = prices(() =>
    Response.json({ state: "given", value: [{ register_pk: BUILDING, units }] }),
  );
  show([unit(101), unit(102)], {}, { fetcher });
  await waitFor(() => expect(folds()[0]?.[1]).toContain("공시 3,500만"));
  expect(asked).toEqual([`?register_pk=${BUILDING}`]);
  unfold("101호");
  expect(screen.getByText("공시가격 2010.06.01")).toBeVisible();
  expect(screen.getByText("3,600만")).toBeVisible();
});

it("says by name that the prices could not be read, and shows the units", async () => {
  const { fetcher } = prices(() => new Response(null, { status: 503 }));
  show([unit(101)], {}, { fetcher });
  expect(await screen.findByText("불러오지 못한 것: 호별 가격")).toBeVisible();
  expect(folds()).toHaveLength(1);
});

it("shows the units whose building the register does not say, and asks their prices", async () => {
  const { asked, fetcher } = prices(() => Response.json({ state: "none" }));
  const units = unitsOf([
    unit(101),
    unit(203, { register_pk: null, floor_kind: "basement", floor_number: 2 }),
  ]);
  renderFound("building", landWith(building()), "loose", { units, fetcher });
  expect(screen.getByRole("region", { name: "동을 모르는 호실" })).toBeVisible();
  expect(folds()).toHaveLength(1);
  expect(folds()[0]?.[1]).toMatch(/^지하 2층/);
  await waitFor(() => expect(asked).toEqual(["?register_pk="]));
});

it("says a building the parcel no longer has is gone", () => {
  renderFound("building", landWith(building()), "99999-9");
  expect(screen.getByRole("region", { name: "건물" })).toHaveTextContent("없어요");
});

it("lists buildings of one purpose by the names the register gives them", () => {
  const flats = { purpose_name: "공동주택" };
  renderParcel(
    landWith(
      building({ ...flats, dong_name: "907동" }),
      building({ ...flats, register_pk: "99999-2" }),
    ),
  );
  unfold("건물");
  const rows = screen.getAllByText(/일반철골구조/).map((note) => note.closest("button"));
  expect(rows.map((row) => row?.textContent)).toEqual([
    expect.stringMatching(/^907동공동주택 · 일반철골구조/),
    expect.stringMatching(/^공동주택일반철골구조/),
  ]);
});
