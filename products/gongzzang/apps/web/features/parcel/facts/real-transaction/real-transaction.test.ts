import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { stopsWith } from "@/tests/stops";
import measured from "./measured-accuracy.json";
import { type Deal, fetchRealTransaction, isInferred, lotOfPnu } from "./real-transaction";

vi.mock("@/lib/public-env", () => ({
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
    transactions: [
      deal("2098-02-01"),
      deal("2097-11-03", { cancelled: true, cancel_date: "2097-12-01" }),
    ],
    transactions_omitted: 0,
  },
  transaction_total: 2,
  attached_via: null,
});

afterEach(() => vi.unstubAllGlobals());

it("says how often a deal is placed right only while the weights it was measured with place them", () => {
  const contract = resolve(
    __dirname,
    "../../../../../../../../platforms/foundation-platform/datasets/sources/rt-molit/rt-molit-real-transaction.contract.json",
  );
  const { place_inference } = JSON.parse(readFileSync(contract, "utf8"));
  const weights = Object.entries(place_inference).filter(([, value]) => typeof value !== "string");
  const digest = createHash("sha256").update(JSON.stringify(weights)).digest("hex");
  expect(measured.placed_by).toBe(Object.keys(measured.regions).length > 0 ? digest : null);
});

describe("real transaction edge", () => {
  it("reads a document that still carries the deals of its 법정동, and one that does not, as the same", async () => {
    const town = { comparables: [], comparables_from: "2095-05-01", region: { datasets: [] } };
    const older = document();
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        Response.json({ ...older, real_transaction: { ...older.real_transaction, ...town } }),
      ),
    );
    const before = await fetchRealTransaction(pnu);
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(document())),
    );
    expect(await fetchRealTransaction(pnu)).toEqual(before);
  });

  it("reads a document of the major the lane still serves until its next whole generation", async () => {
    // 2026-12-19: the readers moved to major 2 first and every request of the lane answered 503.
    const served = {
      ...document(),
      schema_version: "foundation-platform.parcel_real_transaction_by_pnu.v1",
    };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(served)));
    expect((await fetchRealTransaction(pnu))?.transactions).toHaveLength(2);
  });

  it("requests the lane directly and returns the parcel's deals", async () => {
    const fetcher = vi.fn().mockResolvedValue(Response.json(document()));
    vi.stubGlobal("fetch", fetcher);
    const caller = new AbortController();
    const found = await fetchRealTransaction(pnu, caller.signal);
    expect(found?.transactions.map((d) => d.deal_date)).toEqual(["2098-02-01", "2097-11-03"]);
    expect(fetcher).toHaveBeenCalledWith(
      `https://catalog.example.test/v1/parcels/real-transaction/by-pnu/${pnu}`,
      { signal: stopsWith(caller), headers: { accept: "application/json" } },
    );
  });

  it("reads a parcel without a document as none", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(null, { status: 404 })));
    expect(await fetchRealTransaction(pnu)).toBeNull();
  });

  it("tells an inferred link apart", () => {
    const reached = (place_identity_grade: string | null): Deal =>
      deal("2098-02-01", { place_identity_grade });
    expect(isInferred(reached("inferred_ownership_change"))).toBe(true);
    expect(isInferred(reached("code_exact"))).toBe(false);
    expect(isInferred(reached(null))).toBe(false);
  });

  it("carries a scored deal's tier and bundle as the API serves them, and leaves its accuracy", async () => {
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
    expect([linked?.place_tier, linked?.place_lots]).toEqual(["linked", [pnu, neighbour]]);
    expect(linked).not.toHaveProperty("place_accuracy");
    expect(linked && isInferred(linked)).toBe(true);
    expect(lotOfPnu(neighbour)).toBe("5-1");
    expect(lotOfPnu("9999900000203000000")).toBe("산 300");
  });
});
