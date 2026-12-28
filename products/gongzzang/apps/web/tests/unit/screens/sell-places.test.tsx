/** 어디의 무엇을 내놓는지 묻는 물음들: 주소, 무엇을, 어디를, 시설. */

import { Button } from "@perfectory/ui";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BLANK, type Step } from "@/lib/listings/answers";
import { type Answers, isPart, type Place } from "@/lib/listings/schema";
import { Asking } from "@/screens/sell/asking";
import { useWriting } from "@/screens/sell/writing";
import { useMapStore } from "@/stores/map";
import { ADDRESS, building, LOT, landAnswer, PNU, register, unit } from "../../selling";
import { answerPlatform, press, show, words } from "../../show";

const T = words.sell;
const LISTINGS = words.listings;
let answers: Answers;
let go: (step: Step) => void;
let next = 0;

function Question({ from }: { from: Partial<Answers> }) {
  const writing = useWriting("test", () => ({
    answers: { ...BLANK, category: "factory", deal_type: "sale", ...from },
    step: "address",
    fixing: false,
  }));
  answers = writing.answers;
  go = writing.go;
  return (
    <Asking
      title=""
      step={writing.draft.step}
      writing={writing}
      uploads={{ waiting: [], lost: false, add: () => {} }}
      onSubmit={() => {
        next += 1;
      }}
      footer={<Button type="submit">다음</Button>}
    />
  );
}

const lot = (pnu: string, role: string, area_m2: number | null, state = "live") => ({
  pnu,
  place_id: `p_${pnu.slice(11, 15)}`,
  role,
  state,
  area_m2,
});
let sites: object[] = [];
/** 번호로 땅을 찾은 답. 없으면 `landAnswer` 의 것이에요. */
let numbered: object | undefined;

/** 지어낸 주소를 찾아 고르고 `step` 을 물어요. `buildings` 는 그 땅의 대장이에요. */
async function ask(step: Step, buildings: () => Response, from: Partial<Answers> = {}) {
  answerPlatform((call) =>
    numbered && call.includes("/v1/places:lookup")
      ? Response.json(numbered)
      : landAnswer(call, buildings, sites),
  );
  show(<Question from={from} />);
  if (!from.places) {
    fireEvent.change(await screen.findByRole("textbox", { name: T.address.find }), {
      target: { value: "가상로 1" },
    });
    fireEvent.click(await screen.findByRole("button", { name: "가상로 1" }));
    // 지역은 땅이 아니라 고를 것에 없어요.
    expect(screen.queryByRole("button", { name: "가상동" })).toBeNull();
  }
  if (step !== "address") act(() => go(step));
}

const factory = () => Response.json(register([building("99999-1", 100)]));
const two = () => Response.json(register([building("99999-1", 100), building("99999-2", 200)]));
const at = (over: Partial<Place> = {}): Place => ({
  pnu: PNU,
  utilities: {},
  spaces: null,
  ...over,
});
const spaces = () => answers.places[0]?.spaces;
const keys = () => spaces()?.map((space) => space.building_register_key);
const units = () => spaces()?.map(({ unit_id }) => unit_id?.slice(-3));
const box = (name: string | RegExp) => screen.getByRole("checkbox", { name }) as HTMLInputElement;
const write = (name: string, value: string) =>
  fireEvent.change(screen.getByRole("textbox", { name }), { target: { value } });
const ABOVE = (floor_number: number) => ({ floor_kind: "above_ground", floor_number });

beforeEach(() => {
  sessionStorage.clear();
  sites = [];
  numbered = undefined;
  next = 0;
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("주소", () => {
  it("찾아서 고르고, 면적을 보고, 다시 빼요", async () => {
    await ask("address", factory);
    expect(await screen.findByText(ADDRESS)).toBeTruthy();
    expect(await screen.findByText(/330\.5㎡/)).toBeTruthy();
    expect(screen.getByRole("textbox", { name: T.address.more })).toHaveProperty("value", "");
    press(`${ADDRESS} 빼기`);
    expect(answers.places).toEqual([]);
    // 고르지 않고 누르면 넘어가지 않고 무엇을 할지 말해요.
    press("다음");
    expect(await screen.findByText(T.lacks.places)).toBeTruthy();
    expect(next).toBe(0);
  });

  it("지도에서 누른 땅도 고르고, 다른 물음에서는 받지 않아요", async () => {
    await ask("address", factory);
    await screen.findByText(ADDRESS);
    const picking = useMapStore.getState().picking;
    expect(picking?.pnus).toEqual([PNU]);
    act(() => picking?.onPick(LOT));
    await waitFor(() => expect(answers.places.map(({ pnu }) => pnu)).toEqual([PNU, LOT]));
    // 둘째를 대표로 하면 매물의 주소가 돼요.
    press(T.address.makeMain);
    expect(answers.places.map(({ pnu }) => pnu)).toEqual([LOT, PNU]);
    act(() => go("scope"));
    await waitFor(() => expect(useMapStore.getState().picking).toBeNull());
  });

  it("예전 번호로 누른 땅은 지금 번호로, 한 번만 담아요", async () => {
    const before = `9999900102${PNU.slice(10)}`;
    numbered = {
      place_id: "p_0012",
      current_code: PNU,
      history: [{ code: before }, { code: PNU }],
    };
    await ask("address", factory);
    await screen.findByText(ADDRESS);
    await act(async () => useMapStore.getState().picking?.onPick(before));
    expect(answers.places.map(({ pnu }) => pnu)).toEqual([PNU]);
    press(`${ADDRESS} 빼기`);
    await act(async () => useMapStore.getState().picking?.onPick(before));
    await waitFor(() => expect(answers.places.map(({ pnu }) => pnu)).toEqual([PNU]));
  });

  it("나뉘거나 합쳐져 없어진 땅을 누르면 지금 그 자리의 땅을 담아요", async () => {
    await ask("address", factory);
    await screen.findByText(ADDRESS);
    const today = "2a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d";
    answerPlatform((call) => {
      if (call.endsWith(today))
        return Response.json({ place_id: today, now_at: today, current_code: LOT, history: [] });
      return call.includes("/v1/places:lookup")
        ? Response.json({ place_id: "ended", now_at: today, current_code: null, history: [] })
        : landAnswer(call, factory, sites);
    });
    await act(async () => useMapStore.getState().picking?.onPick("9999900101100990000"));
    await waitFor(() => expect(answers.places.map(({ pnu }) => pnu)).toEqual([PNU, LOT]));
    // 다른 이름으로 골라도 이미 담은 땅이에요.
    await act(async () => useMapStore.getState().picking?.onPick(LOT));
    expect(answers.places).toHaveLength(2);
  });

  it("건물이 함께 서 있는 필지를 세고, 빼고, 다시 넣어요", async () => {
    sites = [
      {
        lots: [
          lot(PNU, "site", 330.5),
          lot(LOT, "attached", 1000),
          lot("9999900101100140000", "attached", null, "gone"),
        ],
        land_area_m2: 1330.5,
      },
    ];
    await ask("address", factory);
    expect(await screen.findByText(/합계 1,330\.5㎡/)).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "가상도 가상시 가상동 13 빼기" }));
    expect(answers.kept).toEqual(["p_0013"]);
    expect(screen.getByText(/1개 뺐어요/)).toBeTruthy();
    press("가상도 가상시 가상동 13 다시 넣기");
    expect(answers.kept).toEqual([]);
  });

  it("다른 필지의 면적을 모르면 이 주소의 면적만 말해요", async () => {
    sites = [
      {
        lots: [lot(PNU, "site", 330.5), lot(LOT, "attached", null, "unknown")],
        land_area_m2: null,
        land_area_unknown_reason: "lot_unknown",
      },
    ];
    await ask("address", factory);
    expect(await screen.findByText(/이 주소만 330\.5㎡/)).toBeTruthy();
  });

  it("건물만 팔면 뺄 땅이 없어요", async () => {
    sites = [{ lots: [lot(PNU, "site", 330.5), lot(LOT, "attached", 1000)], land_area_m2: 1330.5 }];
    await ask("address", factory, { scope: "building_only", places: [at()] });
    expect(await screen.findByText(/합계 1,330\.5㎡/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /가상동 13 빼기/ })).toBeNull();
  });
});

describe("무엇을", () => {
  const names = () => screen.getAllByRole("radio").map((radio) => radio.getAttribute("value"));

  it("파는 것과 빌려주는 것을 다르게 묻고, 골라 둔 답이 없어요", async () => {
    await ask("scope", factory, { places: [at()] });
    expect(await screen.findByRole("heading", { name: T.step.scope.sale })).toBeTruthy();
    expect(names()).toEqual(["all", "building_only", "part"]);
    expect(screen.queryByRole("radio", { checked: true })).toBeNull();
    press("다음");
    expect(await screen.findByText(T.lacks.scope)).toBeTruthy();
    expect(next).toBe(0);
    cleanup();
    sessionStorage.clear();
    await ask("scope", factory, { deal_type: "lease", places: [at()] });
    expect(await screen.findByRole("heading", { name: T.step.scope.lease })).toBeTruthy();
    expect(names()).toEqual(["all", "part"]);
  });

  it("전부면 대장의 건물을 모두, 호만 적힌 대장이면 건물 하나를 내놓아요", async () => {
    await ask("scope", two, { places: [at()] });
    fireEvent.click(await screen.findByRole("radio", { name: new RegExp(T.scope.sale.all) }));
    await waitFor(() => expect(keys()).toEqual(["99999-1", "99999-2"]));
    cleanup();
    sessionStorage.clear();
    await ask("scope", () => Response.json(register([], [unit(701, 7)])), { places: [at()] });
    fireEvent.click(await screen.findByRole("radio", { name: /건물만/ }));
    await waitFor(() => expect(spaces()).toEqual([{ pnu: PNU }]));
  });

  it("가져온 매물은 답하기 전까지 그대로 두고, 답해도 적었던 것이 남아요", async () => {
    const high = { floor_height_m: 8.5 };
    const written = { pnu: PNU, building_register_key: "99999-1", facilities: high };
    const places = [at({ utilities: { water_available: true }, spaces: [written] })];
    await ask("scope", factory, { scope: "unsaid", places });
    expect(await screen.findAllByRole("radio", { checked: false })).toHaveLength(3);
    expect(answers.places).toEqual(places);
    fireEvent.click(screen.getByRole("radio", { name: new RegExp(T.scope.sale.all) }));
    await waitFor(() => expect(spaces()).toEqual([written]));
    expect(answers.places[0]?.utilities).toEqual({ water_available: true });
  });
});

describe("어디를", () => {
  const part = { scope: "part", places: [at()] } as const;

  it("하나뿐인 건물은 층을 한 번씩 보이고, 층·넓이·호 번호 가운데 하나를 받아요", async () => {
    await ask("part", factory, part);
    await screen.findByRole("checkbox", { name: "2층" });
    const floors = screen
      .getAllByRole("checkbox")
      .map((each) => each.closest("label")?.textContent);
    expect(floors).toEqual(["지하 1층", "1층", "2층"]);
    press("다음");
    expect(await screen.findByText(T.lacks.part)).toBeTruthy();
    expect(next).toBe(0);
    write(T.part.unitName, "305");
    expect(screen.queryByText(T.lacks.part)).toBeNull();
    fireEvent.click(box("2층"));
    fireEvent.click(box("지하 1층"));
    write("넓이", "120.5");
    expect(spaces()).toMatchObject([
      {
        building_register_key: "99999-1",
        floors: [{ floor_kind: "basement", floor_number: 1 }, ABOVE(2)],
        area_m2: 120.5,
        name: "305",
      },
    ]);
    fireEvent.click(box("지하 1층"));
    fireEvent.click(box("2층"));
    expect(spaces()?.[0]).not.toHaveProperty("floors");
    press("다음");
    await waitFor(() => expect(next).toBe(1));
  });

  it("건물이 여럿이면 통째나 층으로 고르고, 넓이는 하나만 골랐을 때 물어요", async () => {
    await ask("part", two, part);
    const open = async (area: number) =>
      fireEvent.click(await screen.findByRole("button", { name: new RegExp(`연면적 ${area}㎡`) }));
    press("다음");
    expect(await screen.findByText(T.lacks.where)).toBeTruthy();
    await open(200);
    fireEvent.click((await screen.findAllByRole("checkbox", { name: /전부$/ }))[0] as Element);
    expect(keys()).toEqual(["99999-2"]);
    const whole = spaces();
    expect(whole).toEqual([{ pnu: PNU, building_register_key: "99999-2" }]);

    fireEvent.click(box("2층"));
    expect(spaces()?.[0]?.floors).toEqual([{ floor_kind: "basement", floor_number: 1 }, ABOVE(1)]);
    fireEvent.click(box("2층"));
    expect(spaces()).toEqual(whole);

    write("넓이", "50");
    expect(spaces()?.[0]).toMatchObject({ area_m2: 50 });
    await open(100);
    fireEvent.click(screen.getAllByRole("checkbox", { name: /전부$/ })[0] as Element);
    expect(keys()).toEqual(["99999-1", "99999-2"]);
    expect(spaces()?.some(isPart)).toBe(false);
    expect(screen.queryByRole("textbox", { name: "넓이" })).toBeNull();
  });

  it("호로 나뉜 건물은 층을 펼쳐 고르고, 많으면 번호로 찾아요", async () => {
    const many = [
      ...Array.from({ length: 40 }, (_, nth) => unit(701 + nth, 7)),
      ...[201, 202, 203].map((ho) => unit(ho, 2)),
    ];
    await ask("part", () => Response.json(register([], many)), part);
    fireEvent.click(await screen.findByRole("button", { name: /^2층/ }));
    fireEvent.click(box("203호"));
    fireEvent.click(box("201호"));
    fireEvent.click(box("202호"));
    const oneByOne = spaces();
    expect(units()).toEqual(["201", "202", "203"]);
    fireEvent.click(box("2층 전부"));
    expect(spaces()).toEqual([]);
    // 어떻게 골랐든 같은 호면 같은 줄이에요.
    fireEvent.click(box("2층 전부"));
    expect(spaces()).toEqual(oneByOne);
    fireEvent.click(box("202호"));
    expect(screen.getByText("3개 가운데 2개 골랐어요")).toBeTruthy();

    write(T.part.find, "7");
    expect(screen.getByText(/^10개가 더 있어요/)).toBeTruthy();
    write(T.part.find, "740");
    fireEvent.click(box(/^740호/));
    expect(units()).toEqual(["201", "203", "740"]);
    write(T.part.find, "999");
    expect(screen.getByText(T.part.none)).toBeTruthy();
  });

  it("대장에 없는 건물은 층을 적어요", async () => {
    await ask("part", () => new Response(null, { status: 404 }), part);
    const floor = await screen.findByRole("textbox", { name: T.part.floorNumber });
    fireEvent.click(screen.getByRole("radio", { name: T.part.basement }));
    fireEvent.change(floor, { target: { value: "2" } });
    expect(spaces()?.[0]?.floors).toEqual([{ floor_kind: "basement", floor_number: 2 }]);
    fireEvent.change(floor, { target: { value: "" } });
    expect(spaces()).toEqual([{ pnu: PNU, unsaid: true }]);
  });

  it("대장을 못 읽으면 그렇다고 말하고, 이름 없이 이어 적을 수 있어요", async () => {
    await ask("part", () => new Response(null, { status: 400 }), part);
    expect(await screen.findByText(T.register.failed, {}, { timeout: 4_000 })).toBeTruthy();
    expect(spaces()).toBeNull();
    press("다음");
    expect(next).toBe(0);
    press(T.register.without);
    expect(await screen.findByRole("textbox", { name: T.part.floorNumber })).toBeTruthy();
    expect(keys()).toEqual([undefined]);
  });
});

describe("시설", () => {
  it("건물마다 적고, 앞 건물과 같게 적어요", async () => {
    await ask("facility", two, { scope: "all", places: [at()] });
    const height = await screen.findByRole("textbox", { name: "층고" });
    fireEvent.change(height, { target: { value: "8.5" } });
    press(T.facility.cranes.add);
    write("정격 하중", "5");
    expect(spaces()?.[0]?.facilities).toEqual({
      floor_height_m: 8.5,
      hoist_cranes: [{ lifting_type: "hoist", capacity_ton: 5 }],
    });
    fireEvent.click(screen.getByRole("button", { name: /연면적 200㎡/ }));
    fireEvent.click(await screen.findByRole("button", { name: T.facility.sameAsBefore }));
    expect(spaces()?.[1]).toMatchObject({
      building_register_key: "99999-2",
      facilities: { floor_height_m: 8.5 },
    });
  });
});

describe("입주와 그 밖의 조건", () => {
  const choose = async (label: string, option: string) => {
    fireEvent.click(screen.getByRole("button", { name: new RegExp(`${label}$`) }));
    fireEvent.click(await screen.findByRole("option", { name: option }));
  };
  const all = { scope: "all", places: [at()] } as const;

  it("주인이 쓰는 매매에만 팔고 더 쓸지 묻고, 세입자가 있으면 그 계약을 물어요", async () => {
    await ask("facility", factory, all);
    expect(screen.queryByRole("checkbox", { name: T.terms.leaseback })).toBeNull();
    await choose(T.terms.user, LISTINGS.values.OccupancyKind.owner_occupied);
    fireEvent.click(box(T.terms.leaseback));
    write(T.terms.months, "12");
    expect(answers.terms).toEqual({
      occupancy: { kind: "owner_occupied" },
      leaseback: { months: 12 },
    });
    await choose(T.terms.user, LISTINGS.values.OccupancyKind.tenant_occupied);
    expect(screen.queryByRole("checkbox", { name: T.terms.leaseback })).toBeNull();
    write(T.terms.tenant.deposit_krw, "10000000");
    expect(answers.terms.occupancy).toEqual({ kind: "tenant_occupied", deposit_krw: 10_000_000 });
    // 세입자가 없다고 하면 세입자의 보증금은 남지 않아요.
    await choose(T.terms.user, LISTINGS.values.OccupancyKind.vacant);
    expect(answers.terms.occupancy).toEqual({ kind: "vacant" });
    await choose(T.terms.user, T.terms.unsaid);
    expect(answers.terms.occupancy).toBeUndefined();
  });

  it("바로 입주할 수 있으면 날짜는 남지 않아요", async () => {
    const terms = { move_in_type: "date_specified", available_from: "2099-01-02" } as const;
    await ask("facility", factory, { ...all, terms });
    await choose(T.terms.moveIn, LISTINGS.values.MoveInType.immediate);
    fireEvent.click(box(T.terms.moveInAsk));
    fireEvent.click(box(T.terms.equipment));
    expect(answers.terms).toEqual({
      move_in_type: "immediate",
      move_in_negotiable: true,
      equipment_included: true,
    });
  });

  it("토지에는 누가 쓰는지만 물어요", async () => {
    await ask("facility", factory, { category: "land", places: [at({ spaces: [] })] });
    expect(screen.getByRole("button", { name: new RegExp(T.terms.user) })).toBeTruthy();
    expect(screen.queryByText(T.terms.moveIn)).toBeNull();
    expect(screen.queryByRole("checkbox", { name: T.terms.equipment })).toBeNull();
  });

  it("관리비는 임대에 물어요", async () => {
    await ask("price", factory, { ...all, deal_type: "lease" });
    write(T.terms.fee, "300000");
    expect(answers.terms).toEqual({ management_fee_krw: 300_000 });
    cleanup();
    sessionStorage.clear();
    await ask("price", factory, all);
    expect(screen.queryByRole("textbox", { name: T.terms.fee })).toBeNull();
  });

  it("창고인 호실에는 창고 용도도 물어요", async () => {
    const unit = { pnu: PNU, unit_id: "00000000-0000-8000-8000-000000000201" };
    const from = { scope: "part", places: [at({ spaces: [unit] })] } as const;
    await ask("facility", factory, { ...from, category: "warehouse" });
    expect(await screen.findByText(LISTINGS.fields.warehouse_purposes)).toBeTruthy();
    cleanup();
    sessionStorage.clear();
    await ask("facility", factory, from);
    expect(await screen.findByRole("textbox", { name: "층고" })).toBeTruthy();
    expect(screen.queryByText(LISTINGS.fields.warehouse_purposes)).toBeNull();
  });
});
