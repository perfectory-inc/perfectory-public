import { afterEach, describe, expect, it, vi } from "vitest";
import { stopsWith } from "@/tests/stops";
import { type CourtAuctionRound, fetchCourtAuction, todayKst } from "./court-auction";

vi.mock("@/lib/public-env", () => ({
  env: { NEXT_PUBLIC_PARCEL_EDGE_BASE_URL: "https://catalog.example.test" },
}));

// Synthetic only (public-repo fixture-safety): a canonical-but-unused PNU, a made-up case, no real
// court numbers or place names.
const pnu = "9999900000100000000";
const ofCase = { court_office_code: "B999999", case_no: "9999타경00001" };
const photo = { sha256: "a".repeat(64), media_kind: "photo", media_format: "jpg" };
const document = () => ({
  schema_version: "foundation-platform.parcel_court_auction_by_pnu.v1",
  pnu,
  source: { table: "gold.parcel_court_auction", iceberg_snapshot_id: "999990000000000001" },
  court_auction: {
    source_attribution: "대한민국법원 법원경매정보",
    rounds: [
      {
        ...ofCase,
        building_name: "테스트 물건 1",
        court_name: "테스트지방법원",
        property_seq: 1,
        user_case_no: "2099타경1",
        appraisal_amount_krw: 100000000,
        minimum_bid_price_krw: 70000000,
        sale_amount_krw: null,
        sale_date: "2099-01-05",
        sale_time_raw: "10:00",
        sale_place: "제1호 법정",
        failed_bid_count: 1,
      },
    ],
    items: [
      {
        ...ofCase,
        property_seq: 1,
        annexes: [],
        notice_changes: [],
        objects: [],
        schedule: [],
        spec: { first_rank_setting: "2099.1.5. 근저당권" },
      },
    ],
    cases: [
      {
        ...ofCase,
        appraisal: null,
        appraisal_points: [],
        case: { case_name: "부동산임의경매" },
        deliveries: [],
        dividend_notice: null,
        filings: [],
        parties: [],
        photos: [photo],
        related_cases: [],
        survey: null,
      },
    ],
  },
});

const said = ({ case: about, spec, photos }: CourtAuctionRound["detail"]) => [
  about?.case_name,
  spec?.first_rank_setting,
  photos?.length,
];

afterEach(() => vi.unstubAllGlobals());

describe("court auction edge", () => {
  it("requests the lane directly and gives each 목록 what is said once of its item and its case", async () => {
    const { court_auction, ...whole } = document();
    const [round] = court_auction.rounds;
    const rounds = [round, { ...round, item_seq: 2 }, { ...round, property_seq: 2 }];
    const fetcher = vi
      .fn()
      .mockResolvedValue(Response.json({ ...whole, court_auction: { ...court_auction, rounds } }));
    vi.stubGlobal("fetch", fetcher);
    const caller = new AbortController();
    const result = await fetchCourtAuction(pnu, caller.signal);
    expect(result?.rounds[0]).toMatchObject({ ...round });
    expect(result?.rounds.map(({ detail }) => said(detail))).toEqual([
      ["부동산임의경매", "2099.1.5. 근저당권", 1],
      ["부동산임의경매", "2099.1.5. 근저당권", 1],
      ["부동산임의경매", undefined, 1],
    ]);
    expect(fetcher).toHaveBeenCalledWith(
      `https://catalog.example.test/v1/parcels/court-auction/by-pnu/${pnu}`,
      { signal: stopsWith(caller), headers: { accept: "application/json" } },
    );
  });

  it("reads a document that still says the item and the case in every 목록", async () => {
    const { rounds, items, cases, ...rest } = document().court_auction;
    const detail = { ...cases[0], ...items[0] };
    const court_auction = {
      ...rest,
      rounds: [
        { ...rounds[0], photos: [photo], detail },
        { ...rounds[0], photos: [], detail: null },
      ],
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json({ ...document(), court_auction })),
    );
    const auction = await fetchCourtAuction(pnu);
    expect(auction?.rounds.map((round) => said(round.detail))).toEqual([
      ["부동산임의경매", "2099.1.5. 근저당권", 1],
      [undefined, undefined, 0],
    ]);
  });

  it("reads 404 as no auctions and propagates outages", async () => {
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(new Response(null, { status: 404 }))
      .mockResolvedValueOnce(new Response(null, { status: 503 }));
    vi.stubGlobal("fetch", fetcher);
    expect(await fetchCourtAuction(pnu)).toBeNull();
    await expect(fetchCourtAuction(pnu)).rejects.toThrow("503");
  });

  it("refuses a noncanonical PNU before fetching", async () => {
    const fetcher = vi.fn();
    vi.stubGlobal("fetch", fetcher);
    await expect(fetchCourtAuction("../manifest.json")).rejects.toThrow();
    expect(fetcher).not.toHaveBeenCalled();
  });

  it("drops an item the results say was sold on its day, and keeps the day the list was received", async () => {
    const [round] = document().court_auction.rounds;
    const rounds = [round, { ...round, sale_date: "2099-02-05" }];
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        Response.json(
          {
            ...document(),
            court_auction: { ...document().court_auction, rounds, sale_results: [round] },
          },
          { headers: { "x-data-through": "court_auction_item=2099-01-04" } },
        ),
      ),
    );
    const auction = await fetchCourtAuction(pnu);
    expect(auction?.rounds.map(({ sale_date }) => sale_date)).toEqual(["2099-02-05"]);
    expect(auction?.receivedOn).toBe("2099-01-04");
  });

  it("counts days on the Korean calendar", () => {
    // 15:30 UTC is already the next day in Korea.
    expect(todayKst(new Date("2099-01-04T15:30:00Z"))).toBe("2099-01-05");
  });

  it("reads a document with 매각결과", async () => {
    const result = {
      court_office_code: "B",
      case_no: "9999타경00003",
      property_seq: 1,
      item_seq: 1,
      user_case_no: "2099타경3",
      appraisal_amount_krw: 100000000,
      minimum_bid_price_krw: 70000000,
      sale_amount_krw: 81000000,
      sale_date: "2099-01-01",
      failed_bid_count: 1,
    };
    const withResults = {
      ...document(),
      court_auction: { ...document().court_auction, sale_results: [result], sale_result_total: 4 },
    };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(withResults)));
    const auction = await fetchCourtAuction(pnu);
    expect(auction?.sale_results?.[0]?.sale_amount_krw).toBe(81000000);
  });
});
