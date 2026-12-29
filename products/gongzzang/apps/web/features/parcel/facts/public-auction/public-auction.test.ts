import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { onbidMediaSrc } from "@/lib/media/parcel-media";
import { stopsWith } from "@/tests/stops";
import {
  DocumentSchema,
  fetchPublicAuction,
  joinBlocks,
  type PublicAuctionRound,
} from "./public-auction";

vi.mock("@/lib/public-env", () => ({
  env: { NEXT_PUBLIC_PARCEL_EDGE_BASE_URL: "https://catalog.example.test" },
}));

// Synthetic only (public-repo fixture-safety): a canonical-but-unused PNU, a made-up item, no real
// onbid numbers or place names.
const pnu = "9999900000100000000";
const document = () => ({
  schema_version: "foundation-platform.parcel_public_auction_by_pnu.v1",
  pnu,
  source: { table: "gold.parcel_public_auction", iceberg_snapshot_id: "999990000000000001" },
  public_auction: {
    rounds: [
      {
        cltr_mng_no: "X-0001",
        onbid_pbanc_no: 1,
        pbct_no: 11,
        item_name: "테스트 물건 1",
        appraisal_amount_krw: 100000000,
        lowest_bid_price_krw: 70000000,
        bid_begins_at: "2026-01-02T01:00:00.000Z",
        bid_ends_at: "2026-01-05T08:00:00.000Z",
        pbct_nsq: "001",
        land_area_m2: 330,
        building_area_m2: 0,
        share_item_yn: "N",
        usg_scls_ctgr_name: null,
        usg_mcls_ctgr_name: null,
        usg_lcls_ctgr_name: null,
      },
    ],
  },
});

// Two synthetic 64-hex content addresses (not real onbid media).
const photoSha = "a".repeat(64);
const appraisalSha = "b".repeat(64);

// Before every synthetic round's bidding ends.
beforeEach(() => vi.useFakeTimers({ now: new Date("2026-01-03T00:00:00.000Z"), toFake: ["Date"] }));
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("public auction edge", () => {
  it("requests the lane directly and returns its rounds", async () => {
    const fetcher = vi.fn().mockResolvedValue(Response.json(document()));
    vi.stubGlobal("fetch", fetcher);
    const caller = new AbortController();
    const { rounds } = await fetchPublicAuction(pnu, caller.signal);
    expect(rounds).toEqual(
      document().public_auction.rounds.map((round) => ({ ...round, photos: [] })),
    );
    expect(fetcher).toHaveBeenCalledWith(
      `https://catalog.example.test/v1/parcels/public-auction/by-pnu/${pnu}`,
      { signal: stopsWith(caller), headers: { accept: "application/json" } },
    );
  });

  it("keeps a round whose bidding ended until its result comes, not another announcement's", async () => {
    const serve = (opened_at: string) =>
      vi.stubGlobal("fetch", async () =>
        Response.json({
          ...document(),
          public_auction: {
            ...document().public_auction,
            items: [
              { cltr_mng_no: "X-0001", history: [{ pbct_nsq: "001", opened_at }], media: [] },
            ],
          },
        }),
      );
    // Its own ended at 2026-01-05T08:00Z; an earlier announcement had a first round as well.
    serve("2025-06-01T01:00:00.000Z");
    expect((await fetchPublicAuction(pnu)).rounds).toHaveLength(1);
    serve("2026-01-06T01:00:00.000Z");
    expect((await fetchPublicAuction(pnu)).rounds).toEqual([]);
  });

  it("reads 404 as no auctions and propagates outages", async () => {
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(new Response(null, { status: 404 }))
      .mockResolvedValueOnce(new Response(null, { status: 503 }));
    vi.stubGlobal("fetch", fetcher);
    expect(await fetchPublicAuction(pnu)).toEqual({ rounds: [] });
    await expect(fetchPublicAuction(pnu)).rejects.toThrow("503");
  });

  // A document too large for one request is served as pages: no round of any page may be missing.
  it("reads every page and joins each round to its item and announcement on another page", async () => {
    const whole = document();
    const [round] = whole.public_auction.rounds;
    const page = (index: number, content: Record<string, unknown[]>, snapshot = "1") => ({
      ...whole,
      source: { ...whole.source, iceberg_snapshot_id: snapshot },
      page: { index, count: 2 },
      public_auction: { rounds: [], items: [], announcements: [], ...content },
    });
    const later = { ...round, pbct_no: 12, pbct_nsq: "002" };
    const first = page(1, { rounds: [round] });
    const blocks = {
      items: [{ cltr_mng_no: "X-0001" }],
      announcements: [{ onbid_pbanc_no: 1, pbct_no: 11, org_nm: "테스트 기관" }],
    };
    const serve = (second: unknown) =>
      vi.fn(async (url: string) =>
        url.endsWith(`${pnu}/2`)
          ? Response.json(second)
          : Response.json(first, {
              headers: { "X-Data-Through": "onbid_real_estate_item=2099-01-04" },
            }),
      );
    vi.stubGlobal("fetch", serve(page(2, { rounds: [later], ...blocks })));
    const { rounds, receivedOn } = await fetchPublicAuction(pnu);
    expect(receivedOn).toBe("2099-01-04");
    expect(rounds.map((read) => read.pbct_nsq)).toEqual(["001", "002"]);
    expect(rounds.map((read) => read.item?.cltr_mng_no)).toEqual(["X-0001", "X-0001"]);
    expect(rounds[0]?.announcement?.org_nm).toBe("테스트 기관");
    // Pages of two publishes are never drawn as one, nor page 1 alone.
    vi.stubGlobal("fetch", serve(page(2, { rounds: [later] }, "2")));
    await expect(fetchPublicAuction(pnu)).rejects.toThrow("pages");
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) =>
        url.endsWith("/2") ? new Response(null, { status: 404 }) : Response.json(first),
      ),
    );
    await expect(fetchPublicAuction(pnu)).rejects.toThrow("pages");
  });

  it("says a withheld document is withheld, never that the parcel has no auction", async () => {
    const withheld = {
      ...document(),
      page: { index: 1, count: 1 },
      withheld: "document_too_large: synthetic",
      public_auction: { rounds: [] },
    };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(withheld)));
    await expect(fetchPublicAuction(pnu)).rejects.toThrow("withheld");
  });

  it("refuses a noncanonical PNU before fetching", async () => {
    const fetcher = vi.fn();
    vi.stubGlobal("fetch", fetcher);
    await expect(fetchPublicAuction("../manifest.json")).rejects.toThrow();
    expect(fetcher).not.toHaveBeenCalled();
  });
});

describe("public auction media", () => {
  const photo = {
    sha256: photoSha,
    media_kind: "photo",
    sequence: 1,
    title: "정면",
    media_format: "jpg",
    size_bytes: 1234,
  };
  const appraisal = {
    sha256: appraisalSha,
    media_kind: "appraisal",
    sequence: null,
    title: null,
    media_format: "pdf",
    size_bytes: 9999,
  };
  const auction = (public_auction: Record<string, unknown[]>) =>
    joinBlocks(DocumentSchema.parse({ ...document(), public_auction }).public_auction);
  const kinds = (rounds: PublicAuctionRound[]) =>
    rounds.map(({ photos }) => photos.map(({ media_kind }) => media_kind));

  it("gives each round of an item the photos it carries once, in the source's order", () => {
    const { rounds } = document().public_auction;
    const items = [
      { cltr_mng_no: "X-0001", photos: [photo, appraisal] },
      { cltr_mng_no: "X-0002" },
    ];
    expect(
      kinds(
        auction({
          rounds: [...rounds, ...rounds, { ...rounds[0], cltr_mng_no: "X-0002" }],
          items,
        }),
      ),
    ).toEqual([["photo", "appraisal"], ["photo", "appraisal"], []]);
  });

  it("reads a document that still says an item's photos in every round", async () => {
    const rounds = [{ ...document().public_auction.rounds[0], photos: [photo, appraisal] }];
    const public_auction = { rounds, items: [{ cltr_mng_no: "X-0001" }] };
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json({ ...document(), public_auction })),
    );
    expect(kinds((await fetchPublicAuction(pnu)).rounds)).toEqual([["photo", "appraisal"]]);
  });

  // Major 1's strings, `.v1` (which every later revision of the major carries) and
  // the legacy `.v2`; no `.v3` is ever written for a revision.
  it("accepts every string of major 1, and rejects any other version", () => {
    for (const schema_version of [
      "foundation-platform.parcel_public_auction_by_pnu.v1",
      "foundation-platform.parcel_public_auction_by_pnu.v2",
    ]) {
      expect(DocumentSchema.parse({ ...document(), schema_version })).toMatchObject({
        schema_version,
      });
    }
    expect(() =>
      DocumentSchema.parse({
        ...document(),
        schema_version: "foundation-platform.parcel_public_auction_by_pnu.v3",
      }),
    ).toThrow();
  });

  it("rejects a malformed content address so it can never reach an img/href", () => {
    expect(() =>
      auction({
        rounds: [],
        items: [{ cltr_mng_no: "X-0001", photos: [{ ...photo, sha256: "../../etc/passwd" }] }],
      }),
    ).toThrow();
  });

  it("builds the media URL off the configured catalog base, content-addressed by sha256", () => {
    expect(onbidMediaSrc({ sha256: photoSha, media_format: "jpg" })).toBe(
      `https://catalog.example.test/media/display/sha256/${photoSha}.jpg`,
    );
    expect(onbidMediaSrc({ sha256: appraisalSha, media_format: "pdf" })).toBe(
      `https://catalog.example.test/media/document/sha256/${appraisalSha}.pdf`,
    );
  });
});

// A revision-3 document carries each item and announcement round once, beside the
// rounds; the web joins them back onto every round that names them.
describe("public auction blocks", () => {
  it("joins each round to its item and announcement round, and leaves an older round alone", async () => {
    const base = document();
    const revision3 = {
      ...base,
      schema_revision: 3,
      public_auction: {
        rounds: [
          base.public_auction.rounds[0],
          { ...base.public_auction.rounds[0], pbct_no: 12, pbct_nsq: "002" },
          { ...base.public_auction.rounds[0], cltr_mng_no: "X-0002", onbid_pbanc_no: null },
        ],
        items: [
          {
            cltr_mng_no: "X-0001",
            detail: { icdl_cdtn_cont: "현 상태대로", leas_inf_list: [{ irst_div_nm: "주거" }] },
            history: [{ pbct_stat_nm: "유찰", valid_bidder_count: 0 }],
            media: [],
          },
        ],
        announcements: [{ onbid_pbanc_no: 1, pbct_no: 11, org_nm: "합성 기관" }],
      },
    };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(revision3)));
    const { rounds } = await fetchPublicAuction(pnu);
    expect(rounds.map((r) => r.item?.detail?.icdl_cdtn_cont ?? null)).toEqual([
      "현 상태대로",
      "현 상태대로",
      null,
    ]);
    expect(rounds.map((r) => r.announcement?.org_nm ?? null)).toEqual(["합성 기관", null, null]);
    expect(joinBlocks(DocumentSchema.parse(base).public_auction)[0]?.item).toBeUndefined();
  });
});
