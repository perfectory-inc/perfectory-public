import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PlacesField } from "@/components/listings/places-field";
import koMessages from "@/lib/i18n/ko.json";
import listings from "@/lib/i18n/messages/listings.ko.json";
import type { Place } from "@/lib/listings/schema";

const PNU = "9999900101100120003";
const answers: [string, unknown][] = [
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
  floors: [],
  units: [],
});
const register = (...buildings: unknown[]) => ({
  schema_version: "foundation-platform.building_by_pnu_profile.v4",
  pnu: PNU,
  source: { table: "gold.building_panel", iceberg_snapshot_id: "1" },
  buildings,
  unlinked_units: [],
});

const sent = vi.fn();
let places: readonly Place[] = [];

function Form() {
  const [value, setValue] = useState<Place[]>([]);
  places = value;
  return (
    <form onSubmit={sent}>
      <PlacesField
        value={value}
        onChange={setValue}
        offers="building"
        error={undefined}
        inputRef={() => {}}
      />
    </form>
  );
}

/** Finds the made-up address, on whose parcel the register answers `buildings` (a `Response` as it is). */
async function choose(buildings: () => Response): Promise<HTMLInputElement> {
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
    const url = String(input instanceof Request ? input.url : input);
    if (url.includes("/v1/buildings/by-pnu/")) return buildings();
    const found = answers.find(([path]) => url.includes(path));
    return found ? Response.json(found[1]) : new Response(null, { status: 404 });
  });
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <NextIntlClientProvider locale="ko" messages={{ ...koMessages, ...listings }}>
        <Form />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
  const search = screen.getByRole("combobox", { name: "매물 주소" }) as HTMLInputElement;
  fireEvent.change(search, { target: { value: "가상로 1" } });
  const lot = await screen.findByRole("button", { name: "가상로 1" });
  // A region is no parcel: a form does not offer it.
  expect(screen.queryByRole("button", { name: "가상동" })).toBeNull();
  fireEvent.click(lot);
  return search;
}

const keys = () => places[0]?.assets?.map((asset) => asset.building_register_key);

afterEach(() => vi.unstubAllGlobals());

/** A line of facts, each in its own element so that none is broken. */
const line = (text: string) => (_: string, element: Element | null) =>
  element?.textContent === text;

describe("PlacesField", () => {
  it("finds a parcel by its address, shows its address and area, and takes it off again", async () => {
    const search = await choose(() => Response.json(register(building("99999-1", 100))));

    expect(await screen.findByText("가상도 가상시 가상동 12-3")).toBeDefined();
    expect(screen.getByText(line("330.5㎡ (100.0평) · 공장용지"))).toBeDefined();
    expect(search.value).toBe("");
    // The only building is offered, and there is nothing to choose.
    expect(
      await screen.findByText(line("연면적 100㎡ (30.3평) · 지상 2층 · 2001년 사용승인")),
    ).toBeDefined();
    expect(keys()).toEqual(["99999-1"]);

    fireEvent.click(screen.getByRole("button", { name: "가상도 가상시 가상동 12-3 빼기" }));
    await waitFor(() => expect(screen.queryByRole("list", { name: "고른 주소" })).toBeNull());
    expect(document.activeElement).toBe(search);
  });

  it("offers every building of the parcel until one is taken off, and puts it back as it was", async () => {
    await choose(() => Response.json(register(building("99999-1", 100), building("99999-2", 200))));
    const first = await screen.findByRole("checkbox", { name: /연면적 100㎡/ });
    expect(keys()).toEqual(["99999-1", "99999-2"]);

    const height = screen.getAllByLabelText("층고 (m)")[0] as HTMLInputElement;
    fireEvent.change(height, { target: { value: "8.5" } });
    expect(places[0]?.assets?.[0]).toMatchObject({ building_options: { floor_height_m: 8.5 } });
    fireEvent.click(screen.getAllByRole("button", { name: "더하기" })[0] as HTMLElement);
    fireEvent.change(screen.getByLabelText("1번째 정격 하중 (톤)"), { target: { value: "5" } });
    expect(screen.getByText("정격 하중 (톤)")).toBeDefined();
    expect(places[0]?.assets?.[0]).toMatchObject({
      building_options: { hoist_cranes: [{ lifting_type: "hoist", capacity_ton: 5 }] },
    });

    fireEvent.click(screen.getByRole("button", { name: "앞 건물과 같게" }));
    expect(places[0]?.assets?.[1]).toMatchObject({
      building_register_key: "99999-2",
      building_options: { floor_height_m: 8.5 },
    });

    fireEvent.click(first);
    expect(keys()).toEqual(["99999-2"]);
    fireEvent.click(first);
    expect(keys()).toEqual(["99999-1", "99999-2"]);
    expect(places[0]?.assets?.[0]).toMatchObject({ building_options: { floor_height_m: 8.5 } });
  });

  it("says a parcel the register has no building on, and lists one it does not name", async () => {
    await choose(() => new Response(null, { status: 404 }));
    expect(await screen.findByText(/건축물대장에서 이 주소의 건물을 찾지 못했어요/)).toBeDefined();
    expect(places[0]?.assets).toMatchObject([{ asset_type: "building", pnu: PNU }]);
    expect(keys()).toEqual([undefined]);
  });

  it("says the register could not be read and offers nothing by itself", async () => {
    await choose(() => new Response(null, { status: 400 }));
    const without = await screen.findByRole(
      "button",
      { name: "건물을 고르지 않고 적기" },
      { timeout: 4_000 },
    );
    expect(screen.getByText("건축물대장을 불러오지 못했어요")).toBeDefined();
    expect(places[0]?.assets).toBeNull();
    fireEvent.click(without);
    expect(keys()).toEqual([undefined]);
  });
});
