/** 알림: 무엇이 정해졌는지, 할 일이 있는 자리로 가는지, 언제 왔는지, 읽은 것이 되는지. */

import type { Notification } from "@perfectory/platform/member";
import { Toasts } from "@perfectory/ui";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { REPORT_REASONS } from "@/lib/listings/report";
import { NotificationsScreen } from "@/screens/notifications/notifications";
import { placeOf, useSaid } from "@/screens/notifications/said";
import { groupOf, useWhen } from "@/screens/notifications/when";
import { answerPlatform, press, refusal, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn() }));
vi.mock("next/navigation", () => ({ useRouter: () => router }));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
}));

const DETAIL = "/listings/l-1";
const EDIT = "/me/listings/l-1";
const DEAL = "/me/contact/deal/l-1";
const LEAD = "/me/leads/l-1";
const T = words.notifications;

/** 회원 서비스가 그 종류에 적는 대상. */
const targetOf = (kind: string): Notification["target_kind"] => {
  if (kind.startsWith("listing_")) return "listing";
  if (kind.startsWith("business_claim_")) return "business_claim";
  if (kind === "deal_lead_new" || kind === "deal_proposal_sent") return "deal_lead";
  if (kind.startsWith("deal_")) return "deal_request";
  if (kind === "conversation_message" || kind.startsWith("visit_")) return "conversation";
  return "business";
};

const one = (kind: string, detail: unknown = null, more: Partial<Notification> = {}) =>
  ({
    notification_id: `n-${kind}`,
    kind,
    target_kind: "listing",
    target_id: "l-1",
    detail,
    read_at: null,
    created_at: "2026-12-25T00:00:00Z",
    ...more,
  }) as Notification;

function Said({ of }: { of: Notification }) {
  const { title, note } = useSaid()(of);
  return `${title}|${note ?? ""}`;
}
const said = (kind: string, detail?: unknown, given: { inquiry?: string } = {}) => {
  const { container, unmount } = show(
    <Said of={one(kind, detail, { target_kind: targetOf(kind) })} />,
    given,
  );
  const text = container.textContent ?? "";
  unmount();
  return text;
};

describe("a notification", () => {
  it.each([
    ["listing_approved", { visibility: "public" }, "이제 누구나 볼 수 있어요", DETAIL],
    ["listing_approved", { visibility: "private" }, "나만 볼 수 있어요", EDIT],
    ["listing_approved", { visibility: "verified_business" }, "인증한 사업자만 볼 수 있어요", EDIT],
    ["listing_rejected", { still_shown: false }, "고쳐서 다시 요청할 수 있어요", EDIT],
    ["listing_rejected", { still_shown: true }, "지금 공개된 내용은 그대로예요", EDIT],
    ["listing_report_decided", { outcome: "taken_down" }, "확인해서 매물을 내렸어요", null],
    ["listing_report_decided", { outcome: "already_down" }, "이미 내려가 있어요", null],
    ["listing_report_decided", { outcome: "no_problem" }, "문제를 찾지 못했어요", DETAIL],
    ["listing_report_decided", { outcome: "acted" }, "필요한 조치를 했어요", DETAIL],
    ["listing_taken_down", { reason: "wrong_price" }, "신고 사유: 가격이 달라요", EDIT],
    ["listing_warned", { reason: "wrong_price" }, "금액을 확인해 주세요", EDIT],
    ["posting_restricted", { until: "2099-01-01T00:00:00+00:00" }, "2099년 1월 1일까지", null],
    [
      "posting_restricted",
      { until: "2099-01-01T00:00:00+00:00", reasons: ["wrong_price", "wrong_location"] },
      "막은 이유: 가격이 달라요, 위치가 달라요",
      null,
    ],
    [
      "posting_restricted",
      { until: "2099-01-01T00:00:00+00:00", reasons: ["other"], told: "사진이 다른 곳입니다" },
      "막은 이유: 사진이 다른 곳입니다",
      null,
    ],
    ["business_taken_over", { verified_by: "nts" }, "국세청 확인으로", null],
    ["business_taken_over", { verified_by: "staff" }, "직원이 그분의 서류를 확인했어요", null],
    ["business_number_merged", null, "본점 사업자등록증으로", "/me/business?more"],
    [
      "membership_changed",
      { place: "joined", role: "representative" },
      "역할: 대표",
      "/me/business",
    ],
    ["membership_changed", { place: "removed_by_staff" }, "직원이 서류를 확인하고", "/me/business"],
    ["membership_changed", { place: "closed" }, "폐업한 것으로 나와", "/me/business"],
    ["membership_changed", null, "지금 소속을 확인해 주세요", "/me/business"],
    ["business_claim_approved", null, "직원이 서류를 확인했어요", "/me/business"],
    ["business_claim_approved", { verified_by: "roster" }, "명부에 올라", "/me/business"],
    ["business_claim_refused", { verified_by: "roster" }, "확인하지 못했어요", "/me/business"],
    [
      "business_claim_approved",
      { verified_by: "nts" },
      "국세청 확인이 끝나 인증됐어요",
      "/me/business",
    ],
    ["business_claim_refused", { verified_by: "nts" }, "국세청 확인이 끝났지만", "/me/business"],
    ["business_claim_refused", null, "인증할 수 없었어요", "/me/business"],
    ["deal_request_received", null, "담당자가 조건을 보고 전화해요", DEAL],
    ["deal_request_new", null, "새 의뢰가 들어왔어요", null],
    ["deal_listing_sent", null, "담당자가 매물을 보냈어요", DEAL],
    ["deal_answered", null, "보낸 매물에 답이 왔어요", null],
    ["deal_must_agree_again", null, "다시 동의하면 이어서 찾아요", DEAL],
    ["deal_seller_refused", null, "파는 분이 직접 연락만 받아요", DEAL],
    ["listing_entrusted", null, "앞서 직접 나눈 대화는 넘어가지 않고", EDIT],
    ["listing_given_back", { still_shown: true }, "직거래 매물로 다시 보여요", EDIT],
    ["listing_given_back", { still_shown: false, in_review: true }, "바뀌어 검토하고 있어요", EDIT],
    ["listing_given_back", { still_shown: false }, "내려 둔 채로 돌아왔어요", EDIT],
    ["deal_seller_withdrew", null, "중개 계약은 끝나는 날까지 이어져요", null],
    ["deal_lead_new", null, "우리 사무소의 매물을 제안할 수 있어요", LEAD],
    ["deal_proposed", null, "지역 중개사가 매물을 제안했어요", null],
    ["deal_proposal_sent", null, "담당자가 연락해요", LEAD],
    ["deal_still_looking", null, "아직 찾는다고 알려 주시면", DEAL],
    ["listing_asked", null, "그대로면 매물을 열어", EDIT],
    ["listing_lapsed", null, "바로 다시 보여요", EDIT],
    ["listing_removed", { told: "사진이 다른 땅이에요" }, "이유: 사진이 다른 땅이에요", EDIT],
    ["listing_removed", null, "매물을 열어 확인해 주세요", EDIT],
    ["listing_restored", { still_shown: true }, "내리기 전 모습 그대로", EDIT],
    ["listing_restored", { still_shown: false, in_review: true }, "검토하고 있어요", EDIT],
    ["listing_restored", { still_shown: false }, "마저 저장하면", EDIT],
    ["posting_restriction_lifted", null, "매물 올리기를 풀었어요", null],
    ["conversation_message", null, "새 글이 왔어요", "/me/contact/l-1"],
    ["visit_in_a_day", null, "방문 약속이 하루 남았어요", "/me/contact/l-1"],
    ["visit_in_an_hour", null, "방문 약속이 한 시간 남았어요", "/me/contact/l-1"],
  ])("%s %j", (kind, detail, words, place) => {
    expect(said(kind, detail)).toContain(words);
    expect(placeOf(one(kind, detail, { target_kind: targetOf(kind) }))).toBe(place);
  });

  it("to an office is of all its listings asked of that day, and leads to them", () => {
    expect(said("listing_asked", { count: 3 })).toContain("매물 3개를 아직");
    expect(said("listing_lapsed", { count: 2 })).toContain("매물 2개가 안 보여요");
    const office = one("listing_asked", { count: 3 }, { target_kind: "brokerage" });
    expect(placeOf(office)).toBe("/me/listings/answer");
  });

  it("of a listing a report took down says to ask only where someone answers", () => {
    const { object } = T.said.listing_taken_down;
    expect(said("listing_taken_down", null, { inquiry: "help@example.invalid" })).toContain(object);
    expect(said("listing_taken_down")).not.toContain("문의");
  });

  it("from before it said what was decided claims nothing it does not know", () => {
    expect(said("listing_approved")).toContain("검토가 끝났어요.");
    expect(said("business_taken_over")).not.toContain("국세청");
    expect(said("listing_warned", { reason: "a_new_reason" })).toContain("매물 내용을 확인");
    expect(said("listing_report_decided", { outcome: "a_new_outcome" })).toContain("고마워요");
    // 그때의 까닭은 신고한 사람이 고른 것이라 막은 이유가 아니에요.
    const before = said("posting_restricted", {
      until: "2099-01-01T00:00:00+00:00",
      reason: "wrong_price",
    });
    expect(before).toContain("2099년 1월 1일까지");
    expect(before).not.toContain("이유");
    expect(said("a_new_kind")).toBe(`${T.said.unknown}|`);
  });

  it("says which listing it is about, as far as it was told", () => {
    const at = { address: "가상동 603", visibility: "public" };
    expect(said("listing_approved", { ...at, category: "factory" })).toContain(
      "|가상동 603 공장 · 검토가",
    );
    expect(said("listing_approved", { ...at, category: "a_new_one" })).toContain(
      "|가상동 603 · 검토가",
    );
    expect(said("listing_approved", { visibility: "public" })).toContain("|검토가");
  });

  it("has words for every reason a listing is reported for", () => {
    for (const { code } of REPORT_REASONS) expect(T.said.listing_warned).toHaveProperty(code);
  });
});

/** 서울의 금요일 아침 9시 30분. */
const NOW = Date.parse("2026-12-25T00:30:00Z");

function When({ at }: { at: string }) {
  return useWhen()(at, NOW);
}

describe("when it came", () => {
  it.each([
    ["2026-12-25T00:29:30Z", "today", "방금"],
    // 받는 기기의 시계가 늦어요.
    ["2026-12-25T00:31:00Z", "today", "방금"],
    ["2026-12-25T00:20:00Z", "today", "10분 전"],
    ["2026-12-24T15:00:00Z", "today", "9시간 전"],
    ["2026-12-24T14:59:59Z", "week", "12월 24일"],
    ["2026-12-20T15:00:00Z", "week", "12월 21일"],
    ["2026-12-20T14:59:59Z", "before", "12월 20일"],
    ["2025-12-25T00:00:00Z", "before", "2025년 12월 25일"],
  ])("%s is %s, %s", (at, group, words) => {
    expect(groupOf(at, NOW)).toBe(group);
    expect(show(<When at={at} />).container).toHaveTextContent(new RegExp(`^${words}$`));
  });
});

describe("the notifications", () => {
  let news: Notification[];
  let readAll: () => Response | undefined;
  let sent: ReturnType<typeof answerPlatform>;
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers({ now: NOW, toFake: ["Date"] });
    readAll = () => {
      news = news.map((each) => ({ ...each, read_at: "2026-12-25T00:30:00Z" }));
      return undefined;
    };
    sent = answerPlatform((call) => {
      if (call === "GET /me/notifications?limit=200") return Response.json(news);
      if (call === "POST /me/notifications/read") return readAll();
      return undefined;
    });
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });
  const open = () =>
    show(
      <>
        <NotificationsScreen />
        <Toasts />
      </>,
    );

  it("are told by when they came, and one pressed is read and leads to where to act", async () => {
    news = [
      one("listing_rejected"),
      one("business_taken_over", null, { created_at: "2026-12-22T00:00:00Z" }),
      one("listing_approved", null, { created_at: "2026-11-01T00:00:00Z", read_at: "x" }),
    ];
    open();
    const today = await screen.findByRole("heading", { name: T.group.today });
    const groups = screen.getAllByRole("heading", { level: 3 }).map((it) => it.textContent);
    expect(groups).toEqual([T.lastYear, T.group.today, T.group.week, T.group.before]);
    const mine = within(today.parentElement as HTMLElement);
    fireEvent.click(mine.getByRole("button", { name: /고칠 곳이 있어요/ }));
    expect(router.push).toHaveBeenCalledWith(EDIT);
    await waitFor(() =>
      expect(sent("POST /me/notifications/n-listing_rejected/read")).toHaveLength(1),
    );
  });

  it("are all read at once, and say so when that failed", async () => {
    news = [one("listing_rejected")];
    const works = readAll;
    readAll = () => refusal(503, "unavailable");
    open();
    await screen.findByText(T.said.listing_rejected.title);
    press(T.readAll);
    expect(await screen.findByText(T.readFailed)).toBeInTheDocument();
    readAll = works;
    press(T.readAll);
    await waitFor(() => expect(screen.queryByRole("button", { name: T.readAll })).toBeNull());
    expect(screen.getByText(T.said.listing_rejected.title)).toBeInTheDocument();
  });

  it("look read before the service has answered", async () => {
    news = [one("listing_rejected")];
    let answer = () => {};
    answerPlatform((call) => {
      if (call === "GET /me/notifications?limit=200") return Response.json(news);
      if (call === "POST /me/notifications/read")
        return new Promise<Response>((done) => {
          answer = () => done(new Response(null, { status: 204 }));
        });
      return undefined;
    });
    open();
    await screen.findByText(T.said.listing_rejected.title);
    press(T.readAll);
    await waitFor(() => expect(screen.queryByRole("button", { name: T.readAll })).toBeNull());
    answer();
  });

  it("say when there are none", async () => {
    news = [];
    open();
    expect(await screen.findByText(T.none)).toBeInTheDocument();
  });
});
