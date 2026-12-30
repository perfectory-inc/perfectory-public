import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import platformHosts from "@/lib/platform-hosts.json";
import { PNU, renderFound, unfold } from "@/tests/parcel-panel";
import { press } from "@/tests/show";

// The parcel edge's default host (lib/public-env.ts), the connection contract's (SSOT item 7).
const CATALOG = `https://${platformHosts.public.parcel_by_pnu_gateway}`;
// Synthetic 64-hex content addresses only (public-repository-safety): no real media.
const sha = (c: string) => c.repeat(64);
const dong = "가가시 나나구 다다동";

// Made-up case and values: an item in progress with its 물건상세.
const round = {
  court_office_code: "B999999",
  case_no: "20990130000001",
  property_seq: 1,
  item_seq: 1,
  user_case_no: "2099타경1",
  court_name: "합성지방법원",
  sale_date: "2099-04-15",
  detail: {
    case: {
      case_name: "부동산임의경매",
      claim_amount_krw: 150_000_000,
      dividend_demand_deadline: "2099-03-15",
    },
    spec: {
      first_rank_setting: "2099.1.5. 근저당권",
      assumed_rights: "해당사항없음",
      deposit_rate_percent: 10,
    },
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
    appraisal_points: [{ content: "합성도 가나동 소재\n합성역 북쪽" }],
    related_cases: [
      { list: "related", related_user_case_no: "2099타경9", relation_kind_name: "중복" },
    ],
    parties: [
      { kind_name: "채권자", count: 3, names: ["합성 은행", "김○○(○○○○○○)"] },
      { kind_name: "임차인", count: 2, names: [] },
      { kind_name: "압류권자", count: 1 },
    ],
    survey: {
      round_seq: 1,
      surveyed_raw: "2099년01월02일^^",
      lease_text: "임차인 ○○○ 점유",
      objects: [{ object_seq: 1, possession_text: "합성 점유", lease_count: 1 }],
      tenants: [
        {
          object_seq: 1,
          name: "합성 임차인",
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
      round_seq: 1,
      price_basis_date: "2099-01-10",
      appraiser_name: "합성 평가사",
      opinion: "합성 의견",
      report: { sha256: "a".repeat(64), media_format: "pdf", size_bytes: 1000 },
    },
    dividend_notice: {
      commencement_date: "2098-12-01",
      notice_date: "2098-12-10",
      deadline_date: "2099-02-01",
    },
    notice_changes: [
      { list: "correction", change_date: "2099-01-04", change_text: "최저매각가격 정정" },
    ],
    filings: [
      {
        received_date: "2099-02-02",
        filer_role: "채권자",
        document_kind: "보정서",
        action: "제출",
        result: null,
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
  },
};

const COURT = `${PNU}-court-20990130000001-1`;
const showCourt = (...rounds: object[]) =>
  renderFound("sale", COURT, { courtAuction: { rounds, receivedOn: "2099-01-05" } }, { dong });
const showOnbid = (...rounds: object[]) =>
  renderFound("sale", `${PNU}-onbid-X-0001`, { publicAuction: { rounds } }, { dong });
const part = (name: string) =>
  screen.getByRole("heading", { name }).closest("section") as HTMLElement;

describe("what a court sells", () => {
  it("copies the court and the case number beside the way to the court's site", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    showCourt(round);
    press("번호 복사");
    expect(writeText).toHaveBeenCalledWith("합성지방법원 2099타경1");
    press("법원경매정보에서 찾기");
    expect(open).toHaveBeenCalledWith("https://www.courtauction.go.kr/", "_blank", "noopener");
  });

  it("says when, for how much and where, and the day the list was received", () => {
    showCourt({ ...round, minimum_bid_price_krw: 64_000_000, appraisal_amount_krw: 100_000_000 });
    expect(screen.getByRole("heading", { name: "최저 6,400만" })).toBeVisible();
    expect(screen.getByText("감정가 1억 · 감정가의 64%")).toBeVisible();
    // The item gives no address of its own: the parcel's.
    expect(screen.getByText("가가시 나나구 다다동 12-3")).toBeVisible();
    expect(screen.getByText("최저매각가격의 10%")).toBeVisible();
    expect(screen.getByText(/^1월 5일에 받은 법원 자료예요/)).toBeVisible();
  });

  it("shows the days and the rights in the site's words", () => {
    showCourt(round);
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
      "합성 임차인",
    ]) {
      expect(rights.getByText(word)).toBeVisible();
    }
  });

  it("shows the item itself, and opens the pages of its appraisal that may be shown", () => {
    showCourt(round);
    const items = within(part("물건"));
    expect(items.getByText("토지 · 공장용지 · 330㎡")).toBeVisible();
    expect(items.getByText("합성 의견")).toBeVisible();
    expect(items.getByText("합성 평가사")).toBeVisible();
    expect(items.getByText(/^합성도 가나동 소재\s합성역 북쪽$/)).toHaveClass("text--lines");
    expect(screen.queryByText("물건종류"), "no name, no row").toBeNull();
    expect(screen.getByRole("link", { name: /감정평가서/ }).getAttribute("href")).toContain(
      sha("a"),
    );
    expect(
      screen.getByText("일부 쪽만 보여 드려요. 전체는 법원경매정보에서 확인하세요."),
    ).toBeVisible();
  });

  it("names no paper where the appraisal may not be shown", () => {
    const appraisal = { ...round.detail.appraisal, report: null };
    showCourt({ ...round, detail: { ...round.detail, appraisal } });
    expect(screen.queryByRole("heading", { name: "서류" })).toBeNull();
  });

  it("opens a paper that came among the photos as a paper", () => {
    const photos = [
      { sha256: sha("b"), media_kind: "photo", media_format: "jpg" },
      { sha256: sha("c"), media_kind: "photo", media_format: "pdf" },
    ];
    showCourt({ ...round, detail: { ...round.detail, photos } });
    expect(screen.getAllByRole("button", { name: /크게 보기/ })).toHaveLength(1);
    expect(screen.getByRole("link", { name: /첨부 서류 1/ }).getAttribute("href")).toContain(
      sha("c"),
    );
  });

  it("folds the case's record: the role of each and the names the site gives", () => {
    showCourt(round);
    unfold("문건처리내역");
    expect(screen.getByText("채권자 보정서 제출")).toBeVisible();
    unfold("송달내역");
    expect(screen.getByText("채권자대리인 보정명령등본 발송")).toBeVisible();
    unfold("관련사건내역");
    expect(screen.getByText("2099타경9")).toBeVisible();
    unfold("당사자내역");
    const parties = within(part("기록"));
    // A name the site masks stays as it wrote it; those it does not name are counted.
    expect(parties.getByText("채권자").parentElement).toHaveTextContent(
      "채권자합성 은행 · 김○○(○○○○○○) · 그 밖에 1건",
    );
    expect(parties.getByText("임차인").parentElement).toHaveTextContent("임차인2");
    expect(parties.getByText("압류권자").parentElement).toHaveTextContent("압류권자1");
  });

  it("has no column of names, and no appraiser, where the document gives none", () => {
    const { survey, appraisal } = round.detail;
    const tenants = survey.tenants.map(({ name: _, ...tenant }) => tenant);
    showCourt({
      ...round,
      detail: {
        ...round.detail,
        survey: { ...survey, tenants },
        appraisal: { ...appraisal, appraiser_name: null },
      },
    });
    const heads = within(part("권리")).getAllByRole("columnheader");
    expect(heads[0]).toHaveTextContent("점유부분");
    expect(screen.queryByText("감정평가사")).toBeNull();
  });

  it.each([
    ["not read yet", { case: null, spec: null }],
    ["taken down whole", {}],
  ])("shows an item whose detail is %s with what the list says", (_, detail) => {
    showCourt({ ...round, detail });
    expect(screen.queryByRole("heading", { name: "권리" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "기록" })).toBeNull();
    expect(screen.getByText("합성지방법원 2099타경1")).toBeVisible();
  });

  it("shows the case's photos once, however many 목록 of the item are here", () => {
    const photos = [{ sha256: sha("a"), media_kind: "photo", media_format: "jpg" }];
    const detail = { ...round.detail, photos };
    showCourt({ ...round, detail }, { ...round, item_seq: 2, detail });
    expect(screen.getAllByRole("button", { name: /크게 보기/ })).toHaveLength(1);
  });

  it("says an item the list no longer has is gone, once it knows the land stands", async () => {
    showCourt();
    const panel = screen.getByRole("region", { name: "경매" });
    expect(panel).not.toHaveTextContent("없어요");
    await waitFor(() => expect(panel).toHaveTextContent("없어요"));
  });
});

describe("what Onbid sells", () => {
  const ends = {
    cltr_mng_no: "X-0001",
    item_name: "테스트 물건",
    bid_ends_at: "2099-01-01T00:00:00.000Z",
  };
  const photo = (order: number, extra: object = {}) => ({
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
    showOnbid({
      ...ends,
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
    expect(
      screen.getByRole("link", { name: /감정평가서 · 합성 감정평가법인/ }).getAttribute("href"),
    ).toContain(sha("b"));
  });

  it("asks the edge for a size of the original, and the stored file when it cannot make one", () => {
    showOnbid({
      ...ends,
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
      ...Array.from({ length: 45 }, (_, at) => ({
        ...ends,
        photos: [],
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
    showOnbid({ ...ends, photos: [] });
    expect(screen.queryByRole("button", { name: /크게 보기/ })).toBeNull();
    expect(screen.queryByRole("link")).toBeNull();
  });

  // The provider's names of its codes and its own item names as labels, the item's facts and the announcement under
  // their sections.
  it("shows the round's conditions and the item's and announcement's facts in the provider's words", () => {
    showOnbid({
      ...ends,
      photos: [],
      prpt_div_nm: "압류재산",
      cptn_mthod_nm: "일반경쟁",
      usbd_nft: 2,
      eltr_grpr_use_yn: "Y",
      collb_bid_psbl_yn: "N",
      onbid_pbanc_no: 1,
      item: {
        cltr_mng_no: "X-0001",
        detail: {
          icdl_cdtn_cont: "현 상태대로 매각",
          leas_inf_list: [
            {
              irst_div_nm: "주거",
              cltr_inpr_nm: "합성 임차인",
              bid_grtee_amt: "10000000",
              mvin_ymd: "20990101",
            },
          ],
          rgst_prmr_inf_list: [{ irst_div_nm: "근저당권", cltr_inpr_nm: "합성 권리자" }],
          dtbt_rqr_mtrs_list: [{ rgt_rel_cd_nm: "압류", acpm_prpt_bond_dcl_flnm: "합성 세무서" }],
          ocpy_rel_list: [{ ocpy_rel_cd_nm: "점유", acpm_prpt_ocpy_irps_flnm: "김○○" }],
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
      announcement: {
        onbid_pbanc_no: 1,
        pbct_no: 1,
        org_nm: "합성 기관",
        anncm_al_cont: "합성 공고문",
        atch_file_list: [
          { paper_kind: "notice", sha256: sha("9"), media_format: "pdf" },
          { paper_kind: "notice", sha256: sha("9"), media_format: "pdf" }, // the same file again
          { paper_kind: "appraisal", sha256: sha("e"), media_format: "pdf" }, // the item's own appraisal
          { paper_kind: "appraisal", sha256: sha("6"), media_format: "pdf" },
          { paper_kind: "notice", sha256: null },
          { paper_kind: "new_kind", sha256: sha("8"), media_format: "pdf" },
          { sha256: sha("7"), media_format: "pdf" },
        ],
      },
    });
    for (const word of [
      "재산유형",
      "압류재산",
      "일반경쟁",
      "현 상태대로 매각",
      "합성 임차인",
      "합성 권리자",
      "합성 세무서",
      "김○○",
    ]) {
      expect(screen.getByText(word)).toBeVisible();
    }
    expect(screen.getByText("전자보증서가능여부")).toBeVisible(); // Y: shown as a mark
    expect(screen.queryByText("공동입찰가능여부")).toBeNull(); // N: not
    expect(screen.getByText("합성 평가사")).toBeVisible(); // who appraised it, beside the firm
    expect(screen.getByText("1,000만")).toBeVisible(); // a deposit of won, as won
    expect(screen.getAllByText("2099.01.01").length).toBeGreaterThan(0); // the provider's yyyyMMdd, as a date
    unfold("이전 회차 입찰결과");
    expect(screen.getByText("유찰")).toBeVisible();
    // An appraisal opens the pages of it that may be shown; one with none is a name alone.
    expect(screen.getByRole("link", { name: /감정평가서 · 합성 감정평가법인/ })).toBeVisible();
    expect(screen.getByText("감정평가서 · 합성 다른 법인")).toBeVisible();
    expect(screen.getByText("온비드에서 확인하세요")).toBeVisible();
    expect(screen.getAllByRole("link", { name: /감정평가서/ })).toHaveLength(2);
    expect(screen.getAllByText(/^일부 쪽만 보여 드려요. 전체는 온비드에서/)).toHaveLength(2);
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

  it("opens the round's own page at Onbid, and Onbid's front page when a number of it is missing", () => {
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    const numbers = { onbid_cltr_no: 1, onbid_pbanc_no: 2, pbct_no: 3, pbct_cdtn_no: 4 };
    showOnbid({ ...ends, ...numbers, photos: [] });
    press("온비드에서 보기");
    expect(open).toHaveBeenLastCalledWith(
      "https://www.onbid.co.kr/op/cltrpbancinf/cltrdtl/CltrDtlController/mvmnCltrDtl.do?onbidCltrno=1&onbidPbancNo=2&pbctNo=3&pbctCdtnNo=4",
      "_blank",
      "noopener",
    );
    cleanup();
    showOnbid({ ...ends, ...numbers, pbct_no: null, photos: [] });
    press("온비드에서 찾기");
    expect(open).toHaveBeenLastCalledWith("https://www.onbid.co.kr/", "_blank", "noopener");
  });

  it("shows a round whose item says nothing with what the list says", () => {
    showOnbid({ ...ends, photos: [], item: { cltr_mng_no: "X-0001", detail: null } });
    expect(screen.queryByRole("heading", { name: "권리" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "서류" })).toBeNull();
  });
});
