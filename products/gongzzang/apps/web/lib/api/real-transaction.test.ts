import { afterEach, describe, expect, it, vi } from "vitest";
import {
  accuracyPercent,
  coverageGroups,
  fetchRealTransaction,
  formatManwon,
  industrialRegion,
  isInferred,
  lotOfPnu,
} from "./real-transaction";

vi.mock("@/lib/env", () => ({
  env: { NEXT_PUBLIC_PARCEL_EDGE_BASE_URL: "https://catalog.example.test" },
}));

// Synthetic only (public-repo fixture-safety): a canonical-but-unused PNU, no person or place.
const pnu = "9999900000100050000";
const deal = (date: string, extra: Record<string, unknown> = {}) => ({
  dataset_slug: "real_transaction_industrial_trade",
  deal_date: date,
  deal_amount_10k_krw: 52300,
  deposit_10k_krw: null,
  monthly_rent_10k_krw: null,
  rent_kind: null,
  building_type: "일반",
  building_use: "공장",
  building_name: null,
  building_area_m2: 400.5,
  building_area_kind: "total_floor",
  land_area_m2: 800,
  land_area_kind: "plottage",
  floor: null,
  build_year: 2001,
  land_use: "계획관리",
  jimok: null,
  jibun_raw: "5",
  share_dealing_type: null,
  dealing_gbn: "중개거래",
  cancelled: false,
  cancel_date: null,
  place_identity_grade: "code_exact",
  attached_via: null,
  ...extra,
});
const document = () => ({
  schema_version: "foundation-platform.parcel_real_transaction_by_pnu.v2",
  schema_revision: 1,
  pnu,
  source: { table: "gold.parcel_real_transaction", iceberg_snapshot_id: "999990000000000001" },
  real_transaction: {
    as_of_month: "2098-05-01",
    transactions: [
      deal("2098-02-01"),
      deal("2097-11-03", { cancelled: true, cancel_date: "2097-12-01" }),
    ],
    transactions_omitted: 0,
    comparables: [
      {
        deal_date: "2098-04-02",
        deal_amount_10k_krw: 80000,
        land_area_m2: 1000,
        building_area_m2: 500,
        land_use: "계획관리",
        building_use: "공장",
        build_year: 2001,
        jibun_raw: "3**",
        pnu: null,
        place_identity_grade: null,
        place_tier: null,
        place_accuracy: null,
      },
      {
        deal_date: "2098-03-02",
        deal_amount_10k_krw: 8000,
        land_area_m2: 300,
        building_area_m2: 120,
        land_use: "계획관리",
        building_use: "창고",
        build_year: 2010,
        jibun_raw: "4**",
        pnu,
        place_identity_grade: "inferred_score",
        place_tier: "linked",
        place_accuracy: 0.9957,
      },
    ],
    comparables_from: "2095-05-01",
    region: {
      legal_dong_code: "9999900000",
      from: "2097-05-01",
      datasets: [
        {
          dataset_slug: "real_transaction_industrial_trade",
          deal_count: 3,
          cancelled_count: 1,
          land_price_per_m2_10k_krw: { p25: 50, median: 56.3, p75: 62.5 },
          building_price_per_m2_10k_krw: { p25: 100, median: 110, p75: 125 },
        },
      ],
    },
  },
  transaction_total: 2,
  attached_via: null,
});

afterEach(() => vi.unstubAllGlobals());

describe("real transaction edge", () => {
  it("reads a document of the major the lane still serves until its next whole generation", async () => {
    // 2026-12-19: the readers moved to major 2 first and every request of the lane answered 503.
    const served = {
      ...document(),
      schema_version: "foundation-platform.parcel_real_transaction_by_pnu.v1",
    };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(served)));
    expect((await fetchRealTransaction(pnu))?.transactionTotal).toBe(2);
  });

  it("requests the lane directly and returns the parcel's deals with their total", async () => {
    const fetcher = vi.fn().mockResolvedValue(Response.json(document()));
    vi.stubGlobal("fetch", fetcher);
    const signal = new AbortController().signal;
    const found = await fetchRealTransaction(pnu, signal);
    expect(found?.transactionTotal).toBe(2);
    expect(found?.transactions.map((d) => d.deal_date)).toEqual(["2098-02-01", "2097-11-03"]);
    expect(found && industrialRegion(found)?.land_price_per_m2_10k_krw?.median).toBe(56.3);
    expect(fetcher).toHaveBeenCalledWith(
      `https://catalog.example.test/v1/parcels/real-transaction/by-pnu/${pnu}`,
      { signal, headers: { accept: "application/json" } },
    );
  });

  it("reads a parcel without a document as none, and refuses another parcel's document", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(null, { status: 404 })));
    expect(await fetchRealTransaction(pnu)).toBeNull();
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(Response.json({ ...document(), pnu: "9999900000100050001" })),
    );
    await expect(fetchRealTransaction(pnu)).rejects.toThrow(/disagrees/);
  });

  it("writes the provider's 만원 as 억·만원 and tells an inferred link apart", () => {
    expect(formatManwon(52300)).toBe("5억 2,300만원");
    expect(formatManwon(50000)).toBe("5억원");
    expect(formatManwon(8000)).toBe("8,000만원");
    expect(formatManwon(0)).toBe("0원");
    expect(isInferred("inferred_ownership_change")).toBe(true);
    expect(isInferred("code_exact")).toBe(false);
    expect(isInferred(null)).toBe(false);
  });

  it("carries a scored deal's tier, accuracy and bundle as the API serves them", async () => {
    const neighbour = "9999900000100050001";
    const scored = document();
    scored.real_transaction.transactions = [
      deal("2098-02-01", {
        jibun_raw: "5**",
        place_identity_grade: "inferred_score",
        place_tier: "linked",
        place_accuracy: 0.9957,
        place_lots: [pnu, neighbour],
      }),
    ];
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(scored)));
    const found = await fetchRealTransaction(pnu);
    const [linked] = found?.transactions ?? [];
    expect([linked?.place_tier, linked?.place_accuracy, linked?.place_lots]).toEqual([
      "linked",
      0.9957,
      [pnu, neighbour],
    ]);
    expect(isInferred("inferred_score")).toBe(true);
    expect(accuracyPercent(0.9957)).toBe(100);
    expect(accuracyPercent(0.4571)).toBe(46);
    expect(accuracyPercent(null)).toBeNull();
    expect(lotOfPnu(neighbour)).toBe("5-1");
    expect(lotOfPnu("9999900000203000000")).toBe("산 300");
  });

  it("groups the categories not held whole by the month each is held from", async () => {
    const coverage = [
      { dataset_slug: "real_transaction_apartment_trade", from_month: "2097-11" },
      { dataset_slug: "real_transaction_apartment_rent", from_month: null },
      { dataset_slug: "real_transaction_commercial_trade", from_month: "2095-05" },
      { dataset_slug: "real_transaction_officetel_trade", from_month: "2097-11" },
    ];
    const body = document();
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({
              ...body,
              schema_revision: 2,
              real_transaction: { ...body.real_transaction, coverage },
            }),
          ),
      ),
    );
    const read = await fetchRealTransaction(pnu);
    expect(read && coverageGroups(read)).toEqual([
      { fromMonth: "2095-05", datasets: ["real_transaction_commercial_trade"] },
      {
        fromMonth: "2097-11",
        datasets: ["real_transaction_apartment_trade", "real_transaction_officetel_trade"],
      },
      { fromMonth: null, datasets: ["real_transaction_apartment_rent"] },
    ]);
    // A revision 1 document carries no coverage: every category is whole.
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify(document()))),
    );
    const whole = await fetchRealTransaction(pnu);
    expect(whole && coverageGroups(whole)).toEqual([]);
  });
});
