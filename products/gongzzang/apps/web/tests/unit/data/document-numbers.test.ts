/** Documents still under the number a parcel had before its 법정동 was renumbered: each kind is baked at its own edition. */

import { afterEach, expect, it, vi } from "vitest";
import { fetchUnitPrices } from "@/features/parcel/facts/buildings/unit-price";
import { fetchEnergy } from "@/features/parcel/facts/energy/energy";
import { fetchBuildingProfile } from "@/lib/api/building-edge";

const NOW = "9999900000100120003";
const BEFORE = "9999900001100120003";
/** In the 법정동 it was in before, the next lot. */
const OTHER_LOT = "9999900001100120004";
const BUILDING = "00000000-0000-4000-8000-000000000001";
const UNIT = "00000000-0000-4000-8000-000000000002";

const source = (table: string) => ({ table, iceberg_snapshot_id: "1" });
const building = (pnu: string, extra: object) => ({
  pnu,
  source: source("gold.building_panel"),
  buildings: [],
  unlinked_units: [],
  ...extra,
});
const page = (pnu: string, index: number) =>
  building(pnu, {
    schema_version: "foundation-platform.building_by_pnu_page.v3",
    page: { index, count: 2 },
  });

/** Every read answers the document whose address ends the asked one's path. */
const served = (documents: Record<string, unknown>) =>
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
    const { pathname } = new URL(String(input instanceof Request ? input.url : input));
    const found = Object.entries(documents).find(([path]) => pathname.endsWith(path));
    return found ? Response.json(found[1]) : new Response(null, { status: 404 });
  });
afterEach(() => vi.unstubAllGlobals());

/** The three kinds of the parcel NOW, the building's under its own number and the others under `written`. */
const documents = (written: string, buildings = NOW) => ({
  [`/energy/by-pnu/${NOW}`]: {
    schema_version: "foundation-platform.parcel_energy_by_pnu.v1",
    pnu: written,
    source: source("gold.parcel_energy"),
    energy: {
      months: [{ use_ym: "209901", electricity_rows: 1, gas_rows: 0 }],
      electricity_unit: "kWh",
    },
  },
  [`/buildings/by-pnu/${NOW}`]: building(buildings, {
    schema_version: "foundation-platform.building_by_pnu_profile.v6",
  }),
  [`/unit-prices/by-pnu/${NOW}/${BUILDING}`]: {
    schema_version: "foundation-platform.unit_price_by_pnu.v1",
    pnu: written,
    source: source("gold.unit_price"),
    building_id: BUILDING,
    units: [{ id: UNIT, official_price_history: [{ base_date: "20990101", price_won: 1 }] }],
  },
});

it("등록부보다 뒤진 판의 번호가 적힌 문서도 그 땅의 문서로 읽어요", async () => {
  served(documents(BEFORE));
  expect((await fetchEnergy(NOW))?.months).toMatchObject([{ use_ym: "209901" }]);
  expect((await fetchBuildingProfile(NOW)).buildings).toEqual([]);
  expect([...(await fetchUnitPrices(NOW, BUILDING)).keys()]).toEqual([UNIT]);
});

it("지번이 다른 땅의 문서는 어느 것도 읽지 않아요", async () => {
  served(documents(OTHER_LOT, OTHER_LOT));
  await expect(fetchEnergy(NOW)).rejects.toThrow("another lot");
  await expect(fetchBuildingProfile(NOW)).rejects.toThrow("another lot");
  await expect(fetchUnitPrices(NOW, BUILDING)).rejects.toThrow("another lot");
});

it("나뉜 문서는 쪽마다 같은 번호여야 하나로 읽어요", async () => {
  const first = `/buildings/by-pnu/${NOW}`;
  served({ [`${first}/2`]: page(BEFORE, 2), [first]: page(BEFORE, 1) });
  expect((await fetchBuildingProfile(NOW)).buildings).toEqual([]);
  served({ [`${first}/2`]: page(NOW, 2), [first]: page(BEFORE, 1) });
  await expect(fetchBuildingProfile(NOW)).rejects.toThrow("pages in order");
});
