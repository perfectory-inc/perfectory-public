// @vitest-environment happy-dom
import type { DealListingCard, StaffDealRequest, StaffDealRow } from "@perfectory/platform/member";
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRouter } from "next/navigation";
import type { ReactElement } from "react";
import { afterEach, expect, it, vi } from "vitest";

import { type Asked, id, refused, serves, shows, staffWith } from "../testing/serves";
import { DealPage } from "./DealPage";
import { DealSendPage } from "./DealSendPage";
import { DealsPage } from "./DealsPage";
import { HeldPage } from "./HeldPage";

afterEach(() => void vi.useRealTimers());

const ME = staffWith("DealAgent");
const ADMIN = staffWith("Admin");
const card = (more: Partial<DealListingCard> = {}): DealListingCard => ({
  handled_by: "platform_brokerage",
  not_public: false,
  category: "factory",
  price_krw: 1_420_000_000,
  land_area_m2: 1080,
  building_area_m2: 640,
  address: "가람시 솔안리 300",
  photo: null,
  hoists: [],
  ...more,
});
const deal = (more: Partial<StaffDealRequest> = {}): StaffDealRequest => ({
  request_id: id(1),
  number: 1001,
  version: 3,
  member_id: id(9),
  suspended: false,
  side: "buy",
  purpose: "own_use",
  listing_id: null,
  listing: null,
  listing_version: null,
  contract: null,
  settle_on: null,
  conditions: {
    regions: ["99990"],
    categories: ["factory"],
    price_min_krw: null,
    price_max_krw: 2_000_000_000,
    land_area_min_m2: null,
    land_area_max_m2: null,
    building_area_min_m2: null,
    building_area_max_m2: null,
    site: null,
    leaseback: null,
    complex: null,
  },
  note: "호이스트가 있어야 해요",
  status: "working",
  end_reason: null,
  fee_percent: 0.9,
  assigned_to: "1",
  next_contact_on: null,
  must_agree_again: null,
  conversation_id: id(70),
  other_requests: [],
  listings: [],
  proposals: [],
  offices_told: 0,
  resting: false,
  steps: [{ kind: "asked", actor: "member", listing_id: null, detail: {}, words: null, recorded_at: "2026-12-20T04:58:00Z" }],
  created_at: "2026-12-20T04:58:00Z",
  ended_at: null,
  ...more,
});
const offered = (more: Partial<StaffDealRequest["listings"][number]> = {}): StaffDealRequest["listings"][number] => ({
  listing_id: id(2),
  card: card(),
  by_member: false,
  direct_only: false,
  sent: true,
  sent_at: "2026-12-22T01:00:00Z",
  seen: false,
  answer: null,
  answered_at: null,
  ...more,
});
type Answers = Parameters<typeof serves>[0];
function show(page: ReactElement, answers: Answers) {
  serves({
    region_lookup: ({ query }) => ({ found: (query?.codes ?? "").split(",").map((asked) => ({ asked, region: { full_name: "보기도 가람시" } })) }),
    staffNames: () => ({ items: [{ user_id: "1", name: "한보기" }] }),
    staffConversationMessages: () => ({ messages: [], more: false, other_read: 0, state: "open" }),
    ...answers,
  });
  shows(page);
  return userEvent.setup({ delay: null });
}
const one = (answers: Answers, me = ME) => show(<DealPage requestId={id(1)} me={me} />, answers);
const path = { request_id: id(1) };
/** What an act on the request as it was at this version is asked with. */
const onVersion = (version: number, body: object) => ({ path, headers: { "if-match": `"${version}"`, "idempotency-key": expect.any(String) }, body });
const sends = (listing_id: string) => ({ path, headers: { "idempotency-key": expect.any(String) }, body: { listing_id } });
const press = (name: string) => screen.getByRole("button", { name });
const dialog = () => within(screen.getByRole("alertdialog"));

it("lists the requests with the names of their regions and asks for the ones picked", async () => {
  const row = {
    ...deal(),
    waiting_since: new Date().toISOString(),
    due: true,
    next_contact_on: "2020-01-01",
    sent_count: 0,
    answered_count: 0,
    unread_messages: 2,
  } as unknown as StaffDealRow;
  const staffDealRequests = vi.fn(() => ({ items: [row], next_page_token: null }));
  const user = show(<DealsPage me={ME} />, { staffDealRequests });
  const line = within((await screen.findByRole("link", { name: "매수 1001" })).closest("tr") as HTMLElement);
  expect(await line.findByText("보기도 가람시 · 공장")).toBeTruthy();
  for (const text of ["20억원까지", "찾는 중", "보낸 매물 없음", "안 읽은 글 2개", "오늘", "지남", "한보기"]) expect(line.getByText(text)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: /맡은 사람/ }));
  await user.click(screen.getByRole("option", { name: "맡은 사람 없음" }));
  await waitFor(() => expect(staffDealRequests).toHaveBeenLastCalledWith({ query: { assigned: "nobody" } }));
});

it("shows the member's contact only when asked, and says why it may not", async () => {
  const staffDealContact = vi
    .fn()
    .mockRejectedValueOnce(refused(403, "consent_required"))
    .mockResolvedValueOnce({ name: "서보기", phone: "010-0000-0000" });
  const user = one({ staffDealRequest: () => deal(), staffDealContact });
  await user.click(await screen.findByRole("button", { name: "연락처 보기" }));
  expect(await screen.findByText(/회원이 다시 동의해야 합니다/)).toBeTruthy();
  await user.click(press("연락처 보기"));
  expect(await screen.findByText("010-0000-0000")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "연락처 보기" })).toBeNull();
});

it("holds a request whose member must agree again, and names the member's other requests", async () => {
  one({
    staffDealRequest: () =>
      deal({
        must_agree_again: "brokerage_changed",
        note: null,
        other_requests: [{ request_id: id(47), number: 1047 }],
        steps: [{ kind: "agreed", actor: "member", listing_id: null, detail: {}, words: null, recorded_at: "2026-12-21T04:58:00Z" }],
      }),
  });
  expect(await screen.findByText(/중개법인이 바뀌어 회원이 다시 동의해야 합니다/)).toBeTruthy();
  expect(screen.getByText("회원 · 다시 동의했습니다")).toBeTruthy();
  expect(screen.getByRole("link", { name: "1047" }).getAttribute("href")).toBe(`/deals/${id(47)}`);
  for (const name of ["연락처 보기", "매물 골라 보내기"]) expect(screen.queryByRole("button", { name })).toBeNull();
  for (const name of ["통화함", "의뢰 끝내기"]) expect(press(name)).toBeTruthy();
});

it("writes a call down on the version seen, and shows the request as that left it", async () => {
  const recordDealStep = vi.fn(() =>
    deal({ version: 4, steps: [{ kind: "called", actor: "1", listing_id: null, detail: { reached: false }, words: null, recorded_at: "2026-12-21T04:58:00Z" }] }),
  );
  const user = one({ staffDealRequest: () => deal(), recordDealStep });
  await user.click(await screen.findByRole("button", { name: "안 받음" }));
  expect(recordDealStep).toHaveBeenCalledExactlyOnceWith(onVersion(3, { what: { kind: "called", reached: false } }));
  expect(await screen.findByText("한보기 · 전화를 받지 않았습니다")).toBeTruthy();
});

it("keeps a memo that was refused, and says why", async () => {
  const recordDealStep = vi.fn().mockRejectedValueOnce(refused(412, "version_changed")).mockResolvedValueOnce(deal({ version: 5 }));
  const read = vi.fn().mockResolvedValueOnce(deal()).mockResolvedValue(deal({ version: 4 }));
  const user = one({ staffDealRequest: read, recordDealStep });
  const memo = await screen.findByRole<HTMLTextAreaElement>("textbox", { name: "메모" });
  await user.type(memo, "평일 오후에 통화");
  await user.click(press("메모 남기기"));
  expect((await screen.findByRole("alert")).textContent).toContain("그 사이에 의뢰가 바뀌었습니다");
  expect(memo.value).toBe("평일 오후에 통화");
  await user.click(press("메모 남기기"));
  await waitFor(() => expect(memo.value).toBe(""));
  expect(recordDealStep).toHaveBeenLastCalledWith(onVersion(4, { what: { kind: "memo" }, memo: "평일 오후에 통화" }));
});

it("reaches who offers a listing left to us by number, or by a message when they did not agree to that", async () => {
  const staffSellerContact = vi
    .fn()
    .mockRejectedValueOnce(refused(409, "seller_not_consented"))
    .mockResolvedValueOnce({ name: "윤보기", phone: "010-0000-0000" });
  const staffStartSellerConversation = vi.fn(() => ({ conversation_id: id(71) }));
  const entrusted = async () => deal({ listings: [offered({ answer: "broker", by_member: true })] });
  const user = one({ staffDealRequest: entrusted, staffSellerContact, staffStartSellerConversation });
  await user.click(await screen.findByRole("button", { name: "매도자 연락처 보기" }));
  expect(screen.getByText(/12월 22일 맡김/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "거두기" })).toBeNull();
  await user.click(await screen.findByRole("button", { name: "매도자에게 채팅하기" }));
  await user.click(dialog().getByRole("button", { name: "보내기" }));
  expect(staffStartSellerConversation).not.toHaveBeenCalled();
  await user.type(dialog().getByRole("textbox", { name: /보낼 글/ }), "보고 싶어 하는 분이 있습니다");
  await user.click(dialog().getByRole("button", { name: "보내기" }));
  expect(staffStartSellerConversation).toHaveBeenCalledExactlyOnceWith({ path, headers: { "idempotency-key": expect.any(String) }, body: { listing_id: id(2), text: "보고 싶어 하는 분이 있습니다" } });
  await waitFor(() => expect(useRouter().push).toHaveBeenLastCalledWith(`/talks/${id(71)}`));
  cleanup();
  const admin = one({ staffDealRequest: entrusted, staffSellerContact }, ADMIN);
  await admin.click(await screen.findByRole("button", { name: "매도자 연락처 보기" }));
  expect(await screen.findByText("윤보기")).toBeTruthy();
});

it("offers no way to an owner who takes no word from us, nor for a listing not left to us", async () => {
  one({
    staffDealRequest: () =>
      deal({
        listings: [offered({ answer: "broker", direct_only: true }), offered({ listing_id: id(3), answer: "direct" })],
        steps: [{ kind: "seller_refused", actor: "system", listing_id: id(2), detail: {}, words: null, recorded_at: "2026-12-23T01:00:00Z" }],
      }),
  });
  expect(await screen.findByText(/매도자가 중개법인의 연락을 받지 않기로 했습니다/)).toBeTruthy();
  expect(screen.getByText(/^매도자가 중개법인의 연락을 그만 받기로 했습니다 · 가람시/)).toBeTruthy();
  expect(screen.getByText("직접 연락했습니다")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "매도자 연락처 보기" })).toBeNull();
});

it("ends a request only for a reason", async () => {
  const recordDealStep = vi.fn(() => deal({ status: "ended", end_reason: "traded_elsewhere", version: 4 }));
  const user = one({ staffDealRequest: () => deal(), recordDealStep });
  await user.click(await screen.findByRole("button", { name: "의뢰 끝내기" }));
  await user.click(dialog().getByRole("button", { name: "의뢰 끝내기" }));
  expect(recordDealStep).not.toHaveBeenCalled();
  await user.click(dialog().getByRole("radio", { name: "다른 곳에서 거래됨" }));
  await user.click(dialog().getByRole("button", { name: "의뢰 끝내기" }));
  expect(recordDealStep).toHaveBeenCalledExactlyOnceWith(onVersion(3, { what: { kind: "ended", reason: "traded_elsewhere" } }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "의뢰 끝내기" })).toBeNull());
  expect(screen.queryByRole("button", { name: "연락처 보기" })).toBeNull();
});

const site = { address: "가람시 솔안리 300", category: "factory" as const, place_ids: [id(8)], price_krw: null };
const seller = (more: Partial<StaffDealRequest> = {}) => deal({ side: "sell", purpose: "plain", note: null, listings: [], ...more });

it("tells the brokers of a region what is looked for and nothing else, and sends what one proposed", async () => {
  const told = (offices: number) => ({ kind: "offices_told", actor: "1", listing_id: null, detail: { offices }, words: null, recorded_at: "2026-12-21T04:58:00Z" });
  const proposals = [{ listing_id: id(2), card: card({ handled_by: "co_broker" }), organization_id: id(60), office_name: "보기공인중개사사무소", proposed_at: "2026-12-22T04:58:00Z", sent: false }];
  const recordDealStep = vi
    .fn()
    .mockResolvedValueOnce(deal({ version: 4, steps: [told(0)] }))
    .mockResolvedValueOnce(deal({ version: 5, steps: [told(9), told(0)], offices_told: 9, proposals }));
  const sendDealListing = vi.fn(() => deal({ version: 6 }));
  const user = one({ staffDealRequest: () => deal(), recordDealStep, sendDealListing });
  for (const alert of [true, false]) {
    await user.click(await screen.findByRole("button", { name: "중개사에게 알리기" }));
    expect(dialog().getByText("보기도 가람시")).toBeTruthy();
    expect(dialog().queryByText(/호이스트가 있어야/)).toBeNull();
    await user.click(dialog().getByRole("button", { name: "중개사에게 알리기" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(screen.queryByText("이 지역에 알릴 중개사가 없습니다") !== null).toBe(alert);
  }
  expect(recordDealStep).toHaveBeenLastCalledWith(onVersion(4, { what: { kind: "offices_told" } }));
  expect(screen.getByText("2026년 12월 21일에 사무소 9곳에 알렸습니다.")).toBeTruthy();
  expect(press("한 번 더 알리기")).toBeTruthy();
  await user.click(within(screen.getByText("보기공인중개사사무소").closest("tr") as HTMLElement).getByRole("button", { name: "보내기" }));
  await user.click(dialog().getByRole("button", { name: "보내기" }));
  expect(sendDealListing).toHaveBeenCalledWith(sends(id(2)));
});

it("offers nothing to do on a request that rests, and says why", async () => {
  one({ staffDealRequest: () => deal({ resting: true }) });
  expect(await screen.findByText(/쉬는 의뢰입니다/)).toBeTruthy();
  for (const name of ["연락처 보기", "통화함", "매물 골라 보내기", "중개사에게 알리기", "의뢰 끝내기"]) expect(screen.queryByRole("button", { name })).toBeNull();
  expect(screen.queryByText(/의뢰 담당만 할 수 있습니다/)).toBeNull();
});

it("ties the listing made of a place left by its address, and says why another may not be", async () => {
  const recordDealStep = vi
    .fn()
    .mockRejectedValueOnce(refused(409, "not_offered"))
    .mockResolvedValueOnce(seller({ conditions: { ...deal().conditions, site }, listing_id: id(2), listing: card() }));
  const user = one({ staffDealRequest: () => seller({ conditions: { ...deal().conditions, site } }), recordDealStep });
  expect(await screen.findByRole("heading", { name: "매도 의뢰 1001" })).toBeTruthy();
  expect(screen.getByText("맡음")).toBeTruthy();
  for (const name of ["매물 골라 보내기", "중개 계약함", "매매 계약함"]) expect(screen.queryByRole("button", { name })).toBeNull();
  await user.click(press("올린 매물 적기"));
  const address = dialog().getByRole("textbox", { name: /매물의 주소/ });
  await user.type(address, "https://site.example.test/listings/");
  await user.click(dialog().getByRole("button", { name: "적기" }));
  expect(recordDealStep).not.toHaveBeenCalled();
  await user.type(address, id(2));
  await user.click(dialog().getByRole("button", { name: "적기" }));
  expect(await dialog().findByText(/플랫폼중개법인의 매물이 아니거나/)).toBeTruthy();
  await user.click(dialog().getByRole("button", { name: "적기" }));
  expect(recordDealStep).toHaveBeenLastCalledWith(onVersion(3, { what: { kind: "listed", listing_id: id(2) } }));
  expect((await screen.findByRole("link", { name: /솔안리 300 공장/ })).getAttribute("href")).toContain(id(2));
  expect(press("매매 계약함")).toBeTruthy();
});

it("offers no sale of a listing its owner still holds", async () => {
  one({ staffDealRequest: () => seller({ listing_id: id(2), listing: card({ handled_by: "direct" }) }) });
  expect(await screen.findByRole("button", { name: "의뢰 끝내기" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "매매 계약함" })).toBeNull();
  expect(screen.queryByRole("button", { name: "올린 매물 적기" })).toBeNull();
});

it("writes the seller's contract on the listing's own version, and says why a listing may not be held", async () => {
  // The calendar marks the device's today and the page asks Korea's: at noon in Seoul a machine on UTC has the same day.
  vi.setSystemTime("2026-12-10T03:00:00Z");
  const theirs = seller({ listing_id: id(2), listing: card({ handled_by: "direct" }), listing_version: 8 });
  const read = vi
    .fn()
    .mockResolvedValueOnce(theirs)
    .mockResolvedValueOnce(theirs)
    .mockResolvedValue(seller({ listing_id: id(2), listing: card(), listing_version: 9, contract: { starts_on: "2020-01-02", ends_on: "2999-01-02" } }));
  const entrustListing = vi.fn().mockRejectedValueOnce(refused(409, "being_changed")).mockResolvedValueOnce({});
  const user = one({ staffDealRequest: read, entrustListing });
  await user.click(await screen.findByRole("button", { name: "계약 적고 옮기기" }));
  await user.click(dialog().getByRole("button", { name: "계약 적고 옮기기" }));
  expect(dialog().getByText("끝나는 날을 골라 주세요")).toBeTruthy();
  expect(entrustListing).not.toHaveBeenCalled();
  await user.click(dialog().getByRole("button", { name: /끝나는 날/ }));
  await user.click(screen.getByRole("button", { name: /오늘/ }));
  await user.click(dialog().getByRole("button", { name: "계약 적고 옮기기" }));
  expect(await dialog().findByText(/매도자가 고치던 내용이 남아 있습니다/)).toBeTruthy();
  await user.click(dialog().getByRole("button", { name: "계약 적고 옮기기" }));
  const today = "2026-12-10";
  expect(entrustListing).toHaveBeenLastCalledWith({
    path: { listing_id: id(2) },
    headers: { "if-match": '"8"' },
    body: { request_id: id(1), contract_starts_on: today, contract_ends_on: today },
  });
  expect(await screen.findByText("2020년 1월 2일부터 2999년 1월 2일까지")).toBeTruthy();
  expect(screen.getByRole("link", { name: /공짱에서 고치기/ }).getAttribute("href")).toBe(`https://site.example.test/listings/${id(2)}/edit`);
  for (const name of ["계약 기간 고치기", "매매 계약함"]) expect(press(name)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "계약 적고 옮기기" })).toBeNull();
});

it("gives a held listing back on the version seen, and only an agent does", async () => {
  const row = { listing_id: id(2), listing_version: 9, card: card(), request_id: id(1), number: 1001, starts_on: "2020-01-02", ends_on: "2999-01-02", assigned_to: "1" };
  const staffListingsUnderContract = vi.fn().mockResolvedValueOnce({ items: [row], next_page_token: null }).mockResolvedValue({ items: [], next_page_token: null });
  const releaseListing = vi.fn(() => ({}));
  const user = show(<HeldPage me={ME} />, { staffListingsUnderContract, releaseListing });
  expect((await screen.findByRole("link", { name: "매도 1001" })).getAttribute("href")).toBe(`/deals/${id(1)}`);
  await user.click(press("돌려주기"));
  await user.click(dialog().getByRole("button", { name: "돌려주기" }));
  expect(releaseListing).toHaveBeenCalledWith({ path: { listing_id: id(2) }, headers: { "if-match": '"9"' } });
  expect(await screen.findByText("지금 맡은 매물이 없습니다")).toBeTruthy();
  cleanup();
  show(<HeldPage me={ADMIN} />, { staffListingsUnderContract: () => ({ items: [row], next_page_token: null }) });
  await screen.findByRole("link", { name: "매도 1001" });
  expect(screen.queryByRole("button", { name: "돌려주기" })).toBeNull();
});

it("ends a sale by its balance, or goes back to work when it breaks", async () => {
  const settling = deal({
    status: "settling",
    settle_on: "2027-01-15",
    listings: [offered({ answer: "visit" })],
    steps: [{ kind: "sale_signed", actor: "1", listing_id: id(2), detail: { signed_on: "2026-12-20", settle_on: "2027-01-15" }, words: null, recorded_at: "2026-12-20T04:58:00Z" }],
  });
  const recordDealStep = vi.fn(({ body }: Asked) =>
    (body as { what: { kind: string } }).what.kind === "sale_broken" ? deal({ version: 4, listings: settling.listings }) : settling,
  );
  const user = one({ staffDealRequest: () => settling, recordDealStep });
  expect(await screen.findByText("2027년 1월 15일")).toBeTruthy();
  for (const name of ["매물 골라 보내기", "의뢰 끝내기"]) expect(screen.queryByRole("button", { name })).toBeNull();
  await user.click(press("계약이 깨짐"));
  await user.click(dialog().getByRole("button", { name: "계약이 깨짐" }));
  expect(recordDealStep).toHaveBeenLastCalledWith(onVersion(3, { what: { kind: "sale_broken" } }));
  // Back at work, a sale is written again only with the day its balance is due.
  await user.click(await screen.findByRole("button", { name: "매매 계약함" }));
  await user.click(dialog().getByRole("button", { name: "매매 계약함" }));
  expect(recordDealStep).toHaveBeenCalledOnce();
  expect(dialog().getByText("잔금 치를 날을 골라 주세요")).toBeTruthy();
});

it("lets an administrator read and nothing more", async () => {
  one({ staffDealRequest: () => deal() }, ADMIN);
  expect(await screen.findByRole("button", { name: "연락처 보기" })).toBeTruthy();
  for (const name of ["통화함", "메모 남기기", "매물 골라 보내기", "의뢰 끝내기"]) expect(screen.queryByRole("button", { name })).toBeNull();
  expect(screen.getByText(/의뢰 담당만 할 수 있습니다/)).toBeTruthy();
});

it("sends a listing, warning first when it is not open to everyone", async () => {
  const sendDealListing = vi.fn(() =>
    deal({ listings: [offered()] }),
  );
  const hoists = [
    { lifting_type: "hoist", capacity_ton: 5, count: 2 },
    { lifting_type: "crane", capacity_ton: null, count: 1 },
  ];
  const user = show(<DealSendPage requestId={id(1)} me={ME} />, {
    staffDealRequest: () => deal(),
    staffDealCandidates: () => ({ items: [{ listing_id: id(2), card: card({ not_public: true, hoists }), others_on_parcel: 2, sent: false, answer: null }], next_page_token: null }),
    sendDealListing,
  });
  const link = await screen.findByRole("link", { name: /가람시 솔안리 300 공장/ });
  expect(link.getAttribute("href")).toBe(`https://site.example.test/listings/${id(2)}`);
  expect(screen.getByText("5t 2대, 크레인 하중 모름 1대")).toBeTruthy();
  expect(screen.getByText("이 필지에 매물이 2개 더 있음")).toBeTruthy();
  await user.click(press("보내기"));
  expect(dialog().getByText(/매도자에게 보여 줘도 되는지/)).toBeTruthy();
  await user.click(dialog().getByRole("button", { name: "보내기" }));
  expect(sendDealListing).toHaveBeenCalledExactlyOnceWith(sends(id(2)));
  expect(await screen.findByText(/12월 22일 보냄/)).toBeTruthy();
});
