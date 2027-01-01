import { fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  CourtCase,
  CourtItem,
  CourtRound,
  OnbidAnnouncement,
  OnbidItem,
  OnbidRound,
} from "@/features/parcel/sales";
import platformHosts from "@/lib/platform-hosts.json";
import { renderFound, unfold } from "@/tests/parcel-panel";
import { editionOf, parcel, type Said, type Some } from "@/tests/parcels";
import { press } from "@/tests/show";

// The parcel edge's default host (lib/public-env.ts), the connection contract's (SSOT item 7).
const CATALOG = `https://${platformHosts.public.parcel_by_pnu_gateway}`;
// Synthetic 64-hex content addresses only (public-repository-safety): no real media.
const sha = (c: string) => c.repeat(64);

// A made-up case and item in progress, with their 물건상세.
const round: Some<CourtRound> = { item_seq: 1, sale_date: "2099-04-15" };
const LISTED: Some<CourtCase> = {
  court_office_code: "B999999",
  case_no: "20990130000001",
  user_case_no: "2099타경1",
  court_name: "합성지방법원",
};
const READ: Some<CourtCase> = {
  case_name: "부동산임의경매",
  claim_amount_krw: 150_000_000,
  dividend_demand_deadline: "2099-03-15",
  appraisal_points: [{ content: "합성도 가나동 소재" }],
  related_cases: [{ related_user_case_no: "2099타경9", relation_kind_name: "중복" }],
  parties: [
    { kind_name: "채권자", count: 1 },
    { kind_name: "임차인", count: 2 },
  ],
  survey: {
    surveyed_raw: "2099년01월02일^^",
    lease_text: "임차인 ○○○ 점유",
    objects: [{ object_seq: 1, possession_text: "합성 점유", lease_count: 1 }],
    tenants: [
      {
        object_seq: 1,
        usage_raw: "사무실",
        deposit_raw: "10,000,000원",
        monthly_rent_raw: "500,000원",
        move_in_raw: "2099.01.02",
        fixed_date_raw: "미상",
        leased_part_raw: "전부",
      },
    ],
  },
  appraisal: {
    price_basis_date: "2099-01-10",
    opinion: "합성 의견",
    report: { sha256: "a".repeat(64), media_format: "pdf", size_bytes: 1000 },
  },
  dividend_notice: {
    commencement_date: "2098-12-01",
    notice_date: "2098-12-10",
    deadline_date: "2099-02-01",
  },
  filings: [
    {
      received_date: "2099-02-02",
      filer_role: "채권자",
      document_kind: "보정서",
      action: "제출",
    },
  ],
  deliveries: [
    {
      registered_date: "2099-01-28",
      reached_date: "2099-01-30",
      delivery_result: "도달",
      recipient_role: "채권자대리인",
      document_kind: "보정명령등본",
      action: "발송",
    },
  ],
};
const ITEM: Some<CourtItem> = {
  deposit_rate_percent: 10,
  spec: { first_rank_setting: "2099.1.5. 근저당권", assumed_rights: "해당사항없음" },
  schedule: [
    {
      schedule_date: "2099-03-15",
      schedule_time_raw: "1000",
      schedule_kind_name: "합성매각기일",
      schedule_place: "제1호 법정",
      minimum_bid_price_krw: 100_000_000,
      result_name: "합성유찰",
    },
  ],
  objects: [{ object_seq: 1, realty_kind: "토지", land_category: "공장용지", area_raw: "330㎡" }],
  annexes: [{ object_seq: 1, usage_raw: "창고", structure_raw: "판넬조" }],
  notice_changes: [
    { list: "correction", change_date: "2099-01-04", change_text: "최저매각가격 정정" },
  ],
};

const landWith = (said: Said) => parcel(said, { address: { region: "가가시 나나구 다다동" } });
/** The panel of an item with `rounds`, its case and itself read but for what is given otherwise. */
const showCourt = (rounds: Some<CourtRound>[] = [round], about = READ, item = ITEM) => {
  const cases = [{ ...LISTED, ...about, items: [{ property_seq: 1, ...item, rounds }] }];
  const land = landWith({ court_auction: { cases, sale_result_total: 0 } });
  renderFound("sale", land, "court-20990130000001-1", {
    edition: editionOf({ court_auction: "2099-01-05" }),
  });
};
const showOnbid = (
  rounds: Some<OnbidRound>[],
  item: Some<OnbidItem> = {},
  announcement: Some<OnbidAnnouncement> = {},
) => {
  const items = [{ cltr_mng_no: "X-0001", ...item, rounds }];
  const land = landWith({ public_auction: { announcements: [{ ...announcement, items }] } });
  renderFound("sale", land, "onbid-X-0001");
};
const part = (name: string) =>
  screen.getByRole("heading", { name }).closest("section") as HTMLElement;

describe("what a court sells", () => {
  it("copies the court and the case number beside the way to the court's site", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    showCourt();
    press("번호 복사");
    expect(writeText).toHaveBeenCalledWith("합성지방법원 2099타경1");
    press("법원경매정보에서 찾기");
    expect(open).toHaveBeenCalledWith("https://www.courtauction.go.kr/", "_blank", "noopener");
  });

  it("says when, for how much and where, and the day the list was received", () => {
    showCourt([{ ...round, minimum_bid_price_krw: 64_000_000, appraisal_amount_krw: 100_000_000 }]);
    expect(screen.getByRole("heading", { name: "최저 6,400만" })).toBeVisible();
    expect(screen.getByText("감정가 1억 · 감정가의 64%")).toBeVisible();
    // The item gives no address of its own: the parcel's.
    expect(screen.getByText("가가시 나나구 다다동 12-3")).toBeVisible();
    expect(screen.getByText("최저매각가격의 10%")).toBeVisible();
    expect(screen.getByText(/^1월 5일에 받은 법원 자료예요/)).toBeVisible();
  });

  it("shows the days and the rights in the site's words", () => {
    showCourt();
    const days = within(part("날짜와 값"));
    for (const word of ["청구금액", "배당요구종기", "제1호 법정", "합성유찰", "합성매각기일"]) {
      expect(days.getByText(word)).toBeVisible();
    }
    expect(days.getByText("2098.12.10")).toBeVisible();
    expect(days.getByText("최저매각가격 정정")).toBeVisible();
    expect(days.getByText(/^\d{4}\.\d{2}\.\d{2} 10:00$/)).toBeVisible();
    const rights = within(part("권리"));
    for (const word of [
      "2099.1.5. 근저당권",
      "2099년01월02일",
      "임차인 ○○○ 점유",
      "10,000,000원",
    ]) {
      expect(rights.getByText(word)).toBeVisible();
    }
  });

  it("shows the item itself, and its appraisal as a paper to come", () => {
    showCourt();
    const items = within(part("물건"));
    expect(items.getByText("토지 · 공장용지 · 330㎡")).toBeVisible();
    expect(items.getByText("합성 의견")).toBeVisible();
    expect(items.getByText("합성도 가나동 소재")).toBeVisible();
    expect(screen.queryByText("물건종류"), "no name, no row").toBeNull();
    expect(screen.getByText("감정평가서는 준비 중이에요")).toBeVisible();
    expect(screen.queryByRole("link", { name: /감정평가서/ })).toBeNull();
  });

  it("folds the case's record: the role and kind of each, never a name", () => {
    showCourt();
    unfold("문건처리내역");
    expect(screen.getByText("채권자 보정서 제출")).toBeVisible();
    unfold("송달내역");
    expect(screen.getByText("채권자대리인 보정명령등본 발송")).toBeVisible();
    unfold("관련사건내역");
    expect(screen.getByText("2099타경9")).toBeVisible();
    unfold("당사자내역");
    expect(screen.getByText("임차인").parentElement).toHaveTextContent("임차인2");
  });

  it("shows an item whose detail is not read yet with what the list says", () => {
    showCourt([round], {}, {});
    expect(screen.queryByRole("heading", { name: "권리" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "기록" })).toBeNull();
    expect(screen.getByText("합성지방법원 2099타경1")).toBeVisible();
  });

  it("shows the case's photos once, however many 목록 of the item are here", () => {
    const photos = [{ sha256: sha("a"), media_format: "jpg" }];
    showCourt([round, { ...round, item_seq: 2 }], { ...READ, photos });
    expect(screen.getAllByRole("button", { name: /크게 보기/ })).toHaveLength(1);
  });

  it("says an item the parcel no longer has is gone", () => {
    renderFound("sale", landWith({}), "court-20990130000001-1");
    expect(screen.getByRole("region", { name: "경매" })).toHaveTextContent("없어요");
  });
});

describe("what Onbid sells", () => {
  const ends = {
    item_name: "테스트 물건",
    bid_ends_at: "2099-01-01T00:00:00.000Z",
  };
  type Photo = NonNullable<Some<OnbidItem>["photos"]>[number];
  const photo = (order: number, extra: Photo = {}): Photo => ({
    sha256: sha("a"),
    media_kind: "photo",
    sequence: order,
    title: null,
    media_format: "jpg",
    size_bytes: 10,
    ...extra,
  });

  beforeEach(() => {
    // happy-dom's dialog does not open by itself.
    HTMLDialogElement.prototype.showModal = function show(this: HTMLDialogElement) {
      this.open = true;
    };
  });

  it("shows three photos, and all of them in order once one is pressed", () => {
    showOnbid([ends], {
      photos: [
        photo(0, { title: "정면 사진" }),
        ...[1, 2, 3].map((order) => photo(order)),
        photo(4, {
          media_kind: "appraisal",
          sha256: sha("b"),
          media_format: "pdf",
          title: "합성 감정평가법인",
        }),
      ],
    });
    expect(screen.getAllByRole("button", { name: /크게 보기/ })).toHaveLength(3);
    press("사진 4장");
    const viewer = within(screen.getByRole("dialog", { name: "공매 사진" }));
    expect(viewer.getAllByRole("img").map((image) => image.getAttribute("alt"))).toEqual([
      "정면 사진",
      "공매 사진 2",
      "공매 사진 3",
      "공매 사진 4",
    ]);
    fireEvent.click(viewer.getByRole("button", { name: "닫기" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText("감정평가서 · 합성 감정평가법인")).toBeVisible();
    expect(screen.getByText("감정평가서는 준비 중이에요")).toBeVisible();
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("asks the edge for a size of the original, and the stored file when it cannot make one", () => {
    showOnbid([ends], {
      photos: [photo(0, { original: { sha256: sha("e"), media_format: "jpg" } })],
    });
    const image = () =>
      screen.getByRole("button", { name: /크게 보기/ }).querySelector("img") as HTMLImageElement;
    expect(image().src).toBe(
      `${CATALOG}/cdn-cgi/image/width=400,fit=scale-down,format=webp,metadata=none/media/display/sha256/${sha("e")}.jpg`,
    );
    fireEvent.error(image());
    expect(image().src).toBe(`${CATALOG}/media/display/sha256/${sha("e")}.jpg`);
  });

  it("shows twenty rounds at a time, the newest first", () => {
    showOnbid(
      Array.from({ length: 45 }, (_, at) => ({
        ...ends,
        pbct_nsq: String(at + 1),
        bid_ends_at: new Date(Date.UTC(2090, 0, at + 1)).toISOString(),
      })),
    );
    const rounds = () =>
      within(screen.getByRole("region", { name: "회차마다의 최저 입찰가" }))
        .getAllByRole("rowheader")
        .map((cell) => cell.textContent);
    expect(rounds()).toHaveLength(20);
    expect(rounds()[0]).toContain("45");
    press("25개 더 보기");
    press("5개 더 보기");
    expect(rounds()).toHaveLength(45);
    expect(screen.queryByRole("button", { name: /더 보기/ })).toBeNull();
  });

  it("shows no photo, and no paper, of an item that has none", () => {
    showOnbid([ends]);
    expect(screen.queryByRole("button", { name: /크게 보기/ })).toBeNull();
    expect(screen.queryByRole("link")).toBeNull();
  });

  // The provider's names of its codes and its own item names as labels, the item's facts and the announcement under
  // their sections.
  it("shows the round's conditions and the item's and announcement's facts in the provider's words", () => {
    showOnbid(
      [
        {
          ...ends,
          prpt_div_nm: "압류재산",
          cptn_mthod_nm: "일반경쟁",
          usbd_nft: 2,
          eltr_grpr_use_yn: "Y",
          collb_bid_psbl_yn: "N",
        },
      ],
      {
        detail: {
          icdl_cdtn_cont: "현 상태대로 매각",
          leas_inf_list: [{ irst_div_nm: "주거", bid_grtee_amt: "10000000", mvin_ymd: "20990101" }],
          apsl_evl_clg_list: [
            {
              apsl_evl_org_nm: "합성 감정평가법인",
              apsl_appr_nm: "합성 평가사",
              apsl_evl_amt: "100000000",
              sha256: sha("e"),
              media_format: "pdf",
            },
            { apsl_evl_org_nm: "합성 다른 법인", sha256: null, media_format: "pdf" },
            { apsl_evl_org_nm: "합성 금액만", apsl_evl_amt: "100000000" },
          ],
        },
        history: [{ pbct_nsq: "001", pbct_stat_nm: "유찰", valid_bidder_count: 0 }],
        media: [{ sha256: sha("f"), media_kind: "location_map", sequence: 0, media_format: "png" }],
      },
      {
        onbid_pbanc_no: 1,
        org_nm: "합성 기관",
        anncm_al_cont: "합성 공고문",
        atch_file_list: [
          { paper_kind: "notice", sha256: sha("9"), media_format: "pdf" },
          { paper_kind: "notice", sha256: sha("9"), media_format: "pdf" }, // the same file again
          { paper_kind: "appraisal", sha256: sha("e"), media_format: "pdf" }, // the item's own appraisal
          { paper_kind: "appraisal", sha256: sha("6"), media_format: "pdf" },
          { paper_kind: "notice", sha256: null },
          { paper_kind: "new_kind" as "notice", sha256: sha("8"), media_format: "pdf" },
          { sha256: sha("7"), media_format: "pdf" },
        ],
      },
    );
    for (const word of ["재산유형", "압류재산", "일반경쟁", "현 상태대로 매각"]) {
      expect(screen.getByText(word)).toBeVisible();
    }
    expect(screen.getByText("전자보증서가능여부")).toBeVisible(); // Y: shown as a mark
    expect(screen.queryByText("공동입찰가능여부")).toBeNull(); // N: not
    expect(screen.getByText("합성 평가사")).toBeVisible(); // who appraised it, beside the firm
    expect(screen.getByText("1,000만")).toBeVisible(); // a deposit of won, as won
    expect(screen.getAllByText("2099.01.01").length).toBeGreaterThan(0); // the provider's yyyyMMdd, as a date
    unfold("이전 회차 입찰결과");
    expect(screen.getByText("유찰")).toBeVisible();
    // An appraisal is to come, whether its file has landed or not.
    expect(screen.getByText("감정평가서 · 합성 감정평가법인")).toBeVisible();
    expect(screen.getByText("감정평가서 · 합성 다른 법인")).toBeVisible();
    expect(screen.getAllByText("감정평가서는 준비 중이에요")).toHaveLength(3);
    expect(screen.queryByRole("link", { name: /감정평가서/ })).toBeNull();
    unfold("공고");
    expect(screen.getByText("합성 공고문")).toBeVisible();
    expect(screen.getByRole("link", { name: "공고·입찰 안내 1" })).toBeVisible();
    // A file named twice is one paper, and leaves no gap in the numbers.
    expect(screen.getByText("감정평가서 1")).toBeVisible();
    expect(screen.queryByText("감정평가서 2")).toBeNull();
    expect(screen.queryByText("공고·입찰 안내 3")).toBeNull();
    // Those whose kind the name does not say, or is not one of ours, are counted together.
    expect(screen.getByRole("link", { name: "첨부 1" })).toBeVisible();
    expect(screen.getByRole("link", { name: "첨부 2" })).toBeVisible();
    // A paper we do not open: its name, and the announcement that has it.
    expect(screen.getByText("공고·입찰 안내 2")).toBeVisible();
    expect(screen.queryByRole("link", { name: "공고·입찰 안내 2" })).toBeNull();
    expect(screen.getByText("온비드 공고에서 확인하세요 · 1")).toBeVisible();
    expect(screen.queryByText("감정평가서 · 합성 금액만")).toBeNull();
    // The map of where it is comes after the photos.
    expect(screen.getByRole("button", { name: /크게 보기/ })).toBeVisible();
  });
});
