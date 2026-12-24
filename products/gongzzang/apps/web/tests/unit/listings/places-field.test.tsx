import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FacilitiesFold } from "@/components/listings/facilities-fold";
import { OfferedField } from "@/components/listings/offered-field";
import { PlacesField } from "@/components/listings/places-field";
import koMessages from "@/lib/i18n/ko.json";
import listings from "@/lib/i18n/messages/listings.ko.json";
import type { CreateListingFormValues, Place } from "@/lib/listings/schema";

const PNU = "9999900101100120003";
const LOT = "9999900101100130000";
/** The land of a building on the address and on another parcel; none unless a test says so. */
let sites: object[] = [];
const lot = (pnu: string, role: string, area_m2: number | null, state = "live") => ({
  pnu,
  place_id: `p_${pnu.slice(11, 15)}`,
  role,
  state,
  area_m2,
});
const answers: [string, unknown][] = [
  ["/v1/places:lookup", { place_id: "p_0012" }],
  [
    "/v1/search",
    {
      lots: [{ pnu: PNU, place_id: "p1", label: "가상로 1", matched: "exact" }],
      groups: [
        {
          kind: "region",
          hits: [
            { name_id: "r:1", name: "가상동", display_name: "가상동", lat: 36.1235, lon: 127.1235 },
          ],
        },
      ],
    },
  ],
  [
    "/v1/parcels/by-pnu/",
    {
      schema_version: "1",
      pnu: PNU,
      legal_dong: { name: "가상도 가상시 가상동" },
      characteristics: { area_m2: 330.5, land_category: "공장용지" },
    },
  ],
];

const unit = (ho: number, floor_number: number) => ({
  id: `00000000-0000-8000-8000-000000000${ho}`,
  parcel_id: "00000000-0000-8000-8000-000000000009",
  building_id: null,
  building_name: "가상센터",
  dong_name: "",
  ho_name: String(ho),
  ho_number: ho,
  floor_kind: "above_ground",
  floor_number,
  exclusive_area_m2: 84,
  usage_name: "공장",
  structure_name: "",
});

/** A floor's lines, one for each of its uses. */
const floor = (floor_kind: string, floor_number: number, uses = 1) =>
  Array.from({ length: uses }, (_, use) => ({
    floor_row_id: `${floor_kind}:${floor_number}:${use}`,
    floor_kind,
    floor_number,
    floor_index: floor_number,
  }));

const building = (register_pk: string, floor_area_m2: number) => ({
  id: `00000000-0000-8000-8000-00000000000${register_pk.at(-1)}`,
  parcel_id: "00000000-0000-8000-8000-000000000009",
  register_pk,
  purpose_code: "17000",
  structure_code: null,
  purpose_name: "공장",
  floor_area_m2,
  stories: 2,
  below_ground_floors: 0,
  has_rooftop: false,
  rooftop_usage: [],
  built_year: 2001,
  floors: [...floor("above_ground", 2), ...floor("above_ground", 1, 2), ...floor("basement", 1)],
  units: [],
});
const register = (...buildings: unknown[]) => ({
  schema_version: "foundation-platform.building_by_pnu_profile.v4",
  pnu: PNU,
  source: { table: "gold.building_panel", iceberg_snapshot_id: "1" },
  buildings,
  unlinked_units: [],
});

let places: readonly Place[] = [];
let kept: readonly string[] = [];

type Scope = CreateListingFormValues["scope"];
type Deal = CreateListingFormValues["deal_type"];

function Form({ deal, asked, held }: { deal: Deal; asked: Scope; held: Place[] }) {
  const [refused, setRefused] = useState(false);
  const [value, setValue] = useState(held);
  const [scope, setScope] = useState(asked);
  const [out, setOut] = useState<string[]>([]);
  places = value;
  kept = out;
  return (
    <>
      <PlacesField
        value={value}
        onChange={setValue}
        land={false}
        kept={out}
        onKept={scope === "building_only" ? undefined : setOut}
        error={undefined}
        inputRef={() => {}}
      />
      <OfferedField
        scope={scope}
        deal={deal}
        places={value}
        error={refused && scope === null ? "골라 주세요" : undefined}
        missing={refused}
        onChange={(to, said) => {
          setValue(to);
          setScope(said);
        }}
      />
      <FacilitiesFold places={value} onChange={setValue} />
      <button type="button" onClick={() => setRefused(true)}>
        거절
      </button>
    </>
  );
}

/** Finds the made-up address, on whose parcel the register answers `buildings` (a `Response` as it is). */
async function choose(
  buildings: () => Response,
  { deal = "sale" as Deal, scope = null as Scope, held = [] as Place[] } = {},
): Promise<HTMLInputElement> {
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
    const url = String(input instanceof Request ? input.url : input);
    if (url.includes("/v1/buildings/by-pnu/")) return buildings();
    if (url.includes("/building-sites")) {
      return Response.json({ pnu: PNU, place_id: "p_0012", area_m2: 330.5, sites });
    }
    const found = answers.find(([path]) => url.includes(path));
    return found ? Response.json(found[1]) : new Response(null, { status: 404 });
  });
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <NextIntlClientProvider locale="ko" messages={{ ...koMessages, ...listings }}>
        <Form deal={deal} asked={scope} held={held} />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
  const search = screen.getByRole("combobox", { name: "매물 주소" }) as HTMLInputElement;
  if (held.length > 0) return search;
  fireEvent.change(search, { target: { value: "가상로 1" } });
  const lot = await screen.findByRole("button", { name: "가상로 1" });
  // A region is no parcel: a form does not offer it.
  expect(screen.queryByRole("button", { name: "가상동" })).toBeNull();
  fireEvent.click(lot);
  return search;
}

const ABOVE = (floor_number: number) => ({ floor_kind: "above_ground", floor_number });
const keys = () => places[0]?.assets?.map((asset) => asset.building_register_key);

afterEach(() => {
  vi.unstubAllGlobals();
  sites = [];
});

/** A line of facts, each in its own element so that none is broken. */
const line = (text: string) => (_: string, element: Element | null) =>
  element?.textContent === text;

const factory = () => Response.json(register(building("99999-1", 100)));
const answer = (name: string) => fireEvent.click(screen.getByRole("radio", { name }));
const refuse = () => fireEvent.click(screen.getByRole("button", { name: "거절" }));
const kinds = () => places[0]?.assets?.map(({ asset_type }) => asset_type);

describe("PlacesField", () => {
  it("finds a parcel by its address and takes it off again", async () => {
    const search = await choose(factory);
    expect(await screen.findByText("가상도 가상시 가상동 12-3")).toBeDefined();
    expect(screen.getByText(line("330.5㎡ (100.0평) · 공장용지"))).toBeDefined();
    expect(search.value).toBe("");
    fireEvent.click(screen.getByRole("button", { name: "가상도 가상시 가상동 12-3 빼기" }));
    await waitFor(() => expect(screen.queryByRole("list", { name: "고른 주소" })).toBeNull());
    expect(document.activeElement).toBe(search);
  });

  it("counts the other parcels its building stands on, and leaves one out and puts it back", async () => {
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
    await choose(factory);
    expect(await screen.findByText("가상도 가상시 가상동 12-3 외 1필지")).toBeDefined();
    fireEvent.click(screen.getAllByText(line("합계 1,330.5㎡ (402.5평)"))[0] as HTMLElement);
    const lots = within(screen.getByRole("list", { name: "건물이 함께 서 있는 필지" }));
    expect(lots.getAllByRole("listitem")).toHaveLength(2);
    fireEvent.click(lots.getByRole("button", { name: /빼기$/ }));
    expect(kept).toEqual(["p_0013"]);
    expect(screen.queryByText(/외 1필지/)).toBeNull();
    expect(
      screen.getByText(line("330.5㎡ (100.0평) · 공장용지 · 1필지 뺌"), { selector: "span" }),
    ).toBeDefined();
    fireEvent.click(lots.getByRole("button", { name: /다시 넣기$/ }));
    expect(kept).toEqual([]);
    // Where no land is offered there is nothing to leave out.
    answer("건물만");
    expect(lots.queryByRole("button")).toBeNull();
  });

  it("says its own area alone when another parcel's is not known", async () => {
    sites = [
      {
        lots: [lot(PNU, "site", 330.5), lot(LOT, "attached", null, "unknown")],
        land_area_m2: null,
        land_area_unknown_reason: "lot_unknown",
      },
    ];
    await choose(factory);
    expect(await screen.findByText("가상도 가상시 가상동 12-3 외 1필지")).toBeDefined();
    expect(screen.getAllByText(line("이 주소만 330.5㎡ (100.0평)"))).not.toHaveLength(0);
  });
});

describe("OfferedField", () => {
  it("asks a sale and a lease each its question, with no answer chosen", async () => {
    await choose(factory);
    const words = () =>
      (screen.getAllByRole("radio") as HTMLInputElement[]).map((radio) => [
        radio.labels?.[0]?.textContent,
        radio.checked,
      ]);
    expect(screen.getByRole("group", { name: "무엇을 파나요?" })).toBeDefined();
    expect(words()).toEqual([
      ["땅과 건물 전부", false],
      ["건물만", false],
      ["호실·일부", false],
    ]);
    expect(places[0]?.assets).toBeNull();
    refuse();
    expect(screen.getByText("골라 주세요")).toBeDefined();
    cleanup();
    await choose(factory, { deal: "lease" });
    expect(screen.getByRole("group", { name: "무엇을 빌려주나요?" })).toBeDefined();
    expect(words()).toEqual([
      ["건물 전부", false],
      ["호실·일부", false],
    ]);
  });

  it("offers all that the register names, whole, and one building where it names units alone", async () => {
    await choose(() => Response.json(register(building("99999-1", 100), building("99999-2", 200))));
    answer("땅과 건물 전부");
    await waitFor(() => expect(keys()).toEqual(["99999-1", "99999-2"]));
    expect(screen.queryByRole("group", { name: "어디를 파나요?" })).toBeNull();
    cleanup();
    await choose(() => Response.json({ ...register(), unlinked_units: [unit(701, 7)] }));
    answer("건물만");
    await waitFor(() => expect(kinds()).toEqual(["building"]));
    expect(screen.queryByRole("group", { name: "어디를 파나요?" })).toBeNull();
  });

  it("lists the floors, each opened to its units, and finds a unit by its number", async () => {
    const units = [
      ...Array.from({ length: 40 }, (_, at) => unit(701 + at, 7)),
      ...[201, 202, 203].map((ho) => unit(ho, 2)),
    ];
    await choose(() => Response.json({ ...register(), unlinked_units: units }));
    answer("호실·일부");
    let find = await screen.findByRole("searchbox", { name: "호 번호로 찾기" });
    expect(places[0]?.assets).toEqual([]);
    refuse();
    expect(screen.getByText("어디인지 골라 주세요")).toBeDefined();
    const box = (name: string | RegExp) =>
      screen.getByRole("checkbox", { name }) as HTMLInputElement;
    expect(screen.getAllByRole("checkbox")).toHaveLength(2);
    const more = () => screen.getByRole("button", { name: "더 고르기" });
    const chosen = () => screen.getByRole("list", { name: "고른 호" });

    fireEvent.click(screen.getByRole("button", { name: "2층의 호 3개 고르기" }));
    fireEvent.click(box(/^203호/));
    // The first one picked folds the list behind it.
    expect(chosen().textContent).toBe("203호 · 2층 · 84㎡ (25.4평)");
    const where = within(screen.getByRole("group", { name: "어디를 파나요?" }));
    expect(where.queryByRole("checkbox")).toBeNull();
    expect(where.queryByRole("searchbox")).toBeNull();
    expect(document.activeElement).toBe(more());
    fireEvent.click(more());
    for (const ho of [201, 202]) fireEvent.click(box(new RegExp(`^${ho}호`)));
    const oneByOne = places[0]?.assets;
    expect(box("2층").checked).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "2층 전부(3호) 빼기" }));
    expect(places[0]?.assets).toEqual([]);
    fireEvent.click(box("2층"));
    fireEvent.click(more());
    fireEvent.click(screen.getByRole("button", { name: "2층의 호 3개 고르기" }));
    // The same units, however they were picked, are the same lines.
    expect(places[0]?.assets).toEqual(oneByOne);
    expect(places[0]?.assets?.map(({ unit_id }) => unit_id?.slice(-3))).toEqual([
      "201",
      "202",
      "203",
    ]);
    fireEvent.click(box(/^202호/));
    expect([box("2층").checked, box("2층").indeterminate]).toEqual([false, true]);

    find = screen.getByRole("searchbox", { name: "호 번호로 찾기" });
    fireEvent.change(find, { target: { value: "7" } });
    expect(screen.getByText(/^10개가 더 있어요/)).toBeDefined();
    fireEvent.change(find, { target: { value: "740" } });
    fireEvent.click(box(/^740호.*7층 · 84㎡/));
    expect(places[0]?.assets?.map(({ unit_id }) => unit_id?.slice(-3))).toEqual([
      "201",
      "203",
      "740",
    ]);
    expect(screen.queryByText("어디인지 골라 주세요")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "목록 접기" }));
    expect(where.queryByRole("checkbox")).toBeNull();
    expect(within(chosen()).getAllByRole("listitem")).toHaveLength(3);
  });

  it("lists several buildings, whole or by floor, and asks an area of one alone", async () => {
    await choose(() => Response.json(register(building("99999-1", 100), building("99999-2", 200))));
    answer("호실·일부");
    await screen.findByRole("group", { name: "어디를 파나요?" });
    const box = (area: number) =>
      screen.getByRole("checkbox", { name: new RegExp(`연면적 ${area}㎡`) }) as HTMLInputElement;
    fireEvent.click(box(200));
    expect(keys()).toEqual(["99999-2"]);
    // All of it: nothing is missing, and no part is written.
    refuse();
    expect(screen.queryByText("층·넓이·호 번호 가운데 하나는 알려 주세요")).toBeNull();
    expect(places[0]?.assets?.[0]).not.toHaveProperty("part");
    const whole = places[0]?.assets;

    fireEvent.click(screen.getAllByRole("button", { name: /층 고르기$/ })[1] as HTMLElement);
    fireEvent.click(screen.getByRole("checkbox", { name: "2층" }));
    expect(box(200).indeterminate).toBe(true);
    expect(places[0]?.assets?.[0]?.part).toEqual({
      floors: [{ floor_kind: "basement", floor_number: 1 }, ABOVE(1)],
    });
    fireEvent.click(screen.getByRole("checkbox", { name: "2층" }));
    expect(places[0]?.assets).toEqual(whole);

    fireEvent.change(screen.getByLabelText("넓이 (㎡)"), { target: { value: "50" } });
    expect(places[0]?.assets?.[0]?.part).toMatchObject({ area_m2: 50 });
    // An area is said of one building alone.
    fireEvent.click(box(100));
    expect(keys()).toEqual(["99999-1", "99999-2"]);
    expect(places[0]?.assets?.some(({ part }) => part)).toBe(false);
    expect(screen.queryByLabelText("넓이 (㎡)")).toBeNull();
  });

  it("asks which floors of the only building, each named once, or its area or number", async () => {
    await choose(factory);
    answer("호실·일부");
    const floors = await screen.findByRole("group", { name: "어디를 파나요?" });
    const listed = within(floors).getAllByRole("checkbox") as HTMLInputElement[];
    expect(listed.map((box) => box.labels?.[0]?.textContent)).toEqual(["지하 1층", "1층", "2층"]);
    refuse();
    const unsaid = () => screen.queryByText("층·넓이·호 번호 가운데 하나는 알려 주세요");
    expect(unsaid()).not.toBeNull();
    fireEvent.change(screen.getByLabelText("호 번호 (있으면)"), { target: { value: "305" } });
    expect(unsaid()).toBeNull();
    fireEvent.click(screen.getByRole("checkbox", { name: "2층" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "지하 1층" }));
    fireEvent.change(screen.getByLabelText("넓이 (㎡)"), { target: { value: "120.5" } });
    const basement = { floor_kind: "basement", floor_number: 1 };
    expect(places[0]?.assets).toMatchObject([
      {
        building_register_key: "99999-1",
        part: { floors: [basement, ABOVE(2)], area_m2: 120.5, unit_name: "305" },
      },
    ]);
    fireEvent.click(screen.getByRole("checkbox", { name: "지하 1층" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "2층" }));
    expect(places[0]?.assets?.[0]?.part).not.toHaveProperty("floors");
    answer("건물만");
    await waitFor(() => expect(places[0]?.assets?.[0]).not.toHaveProperty("part"));
  });

  it("has the floor written of a building the register does not name", async () => {
    await choose(() => new Response(null, { status: 404 }));
    answer("호실·일부");
    const number = await screen.findByLabelText("층수");
    fireEvent.change(screen.getByLabelText("지상·지하"), { target: { value: "basement" } });
    fireEvent.change(number, { target: { value: "2" } });
    expect(places[0]?.assets?.[0]?.part).toEqual({
      floors: [{ floor_kind: "basement", floor_number: 2 }],
    });
    fireEvent.change(number, { target: { value: "" } });
    expect(places[0]?.assets?.[0]?.part).toEqual({});
  });

  it("says the register could not be read and offers nothing by itself", async () => {
    await choose(() => new Response(null, { status: 400 }));
    answer("땅과 건물 전부");
    const without = await screen.findByRole(
      "button",
      { name: "불러오지 않고 계속 적기" },
      { timeout: 4_000 },
    );
    expect(screen.getByText("건축물대장을 불러오지 못했어요")).toBeDefined();
    expect(places[0]?.assets).toBeNull();
    fireEvent.click(without);
    expect(keys()).toEqual([undefined]);
  });

  it("leaves an imported listing as it is until its question is answered", async () => {
    const line = { is_primary: false, order_number: 0, pnu: PNU };
    const water = { water_connected: true };
    const written = { ...line, asset_type: "building", building_register_key: "99999-1" } as const;
    const options = { building_options: { floor_height_m: 8.5 } };
    const land = { ...line, asset_type: "land", land_options: water } as const;
    const held = [{ pnu: PNU, assets: [{ ...written, ...options }, land] }];
    await choose(factory, { scope: "unsaid", held });
    expect(screen.getAllByRole("radio", { checked: false })).toHaveLength(3);
    expect(places).toBe(held);
    answer("땅과 건물 전부");
    // What was written of the same building and of its land stays.
    await waitFor(() =>
      expect(places[0]?.assets).toMatchObject([options, { land_options: water }]),
    );
    answer("건물만");
    await waitFor(() => expect(kinds()).toEqual(["building"]));
    expect(places[0]?.assets).toMatchObject([options]);
  });
});

describe("the folds", () => {
  it("writes the facilities of each building, and copies the one before", async () => {
    await choose(() => Response.json(register(building("99999-1", 100), building("99999-2", 200))));
    answer("땅과 건물 전부");
    const height = (await screen.findAllByLabelText("층고 (m)"))[0] as HTMLInputElement;
    fireEvent.change(height, { target: { value: "8.5" } });
    fireEvent.click(screen.getAllByRole("button", { name: "더하기" })[0] as HTMLElement);
    fireEvent.change(screen.getByLabelText("1번째 정격 하중 (톤)"), { target: { value: "5" } });
    expect(places[0]?.assets?.[0]).toMatchObject({
      building_options: {
        floor_height_m: 8.5,
        hoist_cranes: [{ lifting_type: "hoist", capacity_ton: 5 }],
      },
    });
    fireEvent.click(screen.getByRole("button", { name: "앞 건물과 같게" }));
    expect(places[0]?.assets?.[1]).toMatchObject({
      building_register_key: "99999-2",
      building_options: { floor_height_m: 8.5 },
    });
  });

  it("gives a building taken off back as it was written", async () => {
    await choose(() => Response.json(register(building("99999-1", 100), building("99999-2", 200))));
    answer("땅과 건물 전부");
    const height = (await screen.findAllByLabelText("층고 (m)"))[0] as HTMLInputElement;
    fireEvent.change(height, { target: { value: "8.5" } });
    answer("호실·일부");
    fireEvent.click(await screen.findByRole("checkbox", { name: /연면적 100㎡/ }));
    expect(places[0]?.assets).toMatchObject([
      { building_register_key: "99999-1", building_options: { floor_height_m: 8.5 } },
    ]);
  });
});
