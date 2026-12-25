// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { afterEach, expect, it, vi } from "vitest";

import {
  ApiError,
  type Conversation,
  type ConversationMessage,
  type ConversationMessages,
  type DawneerClient,
  type SessionInfo,
} from "../api/client";
import { Talk } from "./Talk";
import { TalkPage, TalksPage } from "./TalkPages";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const id = (n: number) => `00000000-0000-7000-8000-${String(n).padStart(12, "0")}`;
const ME: SessionInfo = {
  sub: "1",
  name: "한보기",
  email: "s@example.test",
  roles: ["DealAgent"],
  csrf: "x",
  gongzzang: "https://site.example.test",
  ends_in_seconds: 1800,
};
const message = (number: number, text: string, mine = false): ConversationMessage => ({
  number,
  text,
  mine,
  by_me: mine,
  author: null,
  photos: [],
  unsent: false,
  visit: null,
  listing: null,
  reply_to: null,
  sent_at: "2026-12-24T01:02:00Z",
});
const page = (messages: ConversationMessage[], more: Partial<ConversationMessages> = {}): ConversationMessages => ({
  messages,
  more: false,
  other_read: 0,
  unsent: [],
  visits: [],
  state: "open",
  mine_to_open: false,
  read_only: false,
  ...more,
});
const talked = (more: Partial<Conversation>): Conversation => ({
  conversation_id: id(70),
  for_a_buyer: false,
  last_message: { text: "네, 볼 수 있어요", photos: 0, unsent: false, visit: null, listing: false, mine: false, sent_at: "2026-12-24T01:02:00Z" },
  listing: { listing_id: id(2), address: "가람시 솔안리 300", category: "factory", photo: null, published: true },
  mine_to_open: false,
  read_only: false,
  other: { kind: "member", name: "느린고래", changed_at: null, changed_to: null },
  request: null,
  state: "open",
  visit: null,
  unread: 0,
  ...more,
});

function show(screenOf: (client: DawneerClient) => ReactNode, client: Partial<Record<keyof DawneerClient, unknown>>) {
  const queries = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={queries}>{screenOf({ readConversation: async () => {}, ...client } as unknown as DawneerClient)}</QueryClientProvider>
    </I18nProvider>,
  );
  return { user: userEvent.setup({ delay: null }), again: () => queries.refetchQueries({ queryKey: ["talk", id(70)] }) };
}
const talk = (client: Partial<Record<keyof DawneerClient, unknown>>, acts = true) =>
  show((c) => <Talk client={c} id={id(70)} title="회원과의 대화" who="의뢰한 회원" acts={acts} />, client);
const field = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "보낼 글" });
const log = () => screen.getByRole("log", { name: /대화$/ }).textContent ?? "";
const send = async (user: ReturnType<typeof userEvent.setup>, text: string) => {
  await user.type(await field(), text);
  await user.click(screen.getByRole("button", { name: "보내기" }));
};

it("asks for what came before its own message too, when the two crossed", async () => {
  const conversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([message(1, "안녕하세요")]))
    .mockResolvedValueOnce(page([message(2, "토요일도 되나요"), message(3, "언제 볼까요", true)], { other_read: 3 }));
  const { user, again } = talk({ conversationMessages, sendMessage: async () => message(3, "언제 볼까요", true) });
  await send(user, "언제 볼까요");
  await waitFor(() => expect(log()).toContain("언제 볼까요"));
  await again();
  expect(conversationMessages).toHaveBeenLastCalledWith(id(70), { after: 1 });
  await waitFor(() => expect(log()).toMatch(/안녕하세요.*토요일도 되나요.*언제 볼까요.*읽음/s));
  expect(log().match(/언제 볼까요/g)).toHaveLength(1);
});

it("sends a message that did not go again with the same key", async () => {
  const sendMessage = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(message(1, "네", true));
  const { user } = talk({ conversationMessages: async () => page([]), sendMessage });
  await send(user, "네");
  await user.click(await screen.findByRole("button", { name: "다시 보내기" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "다시 보내기" })).toBeNull());
  expect(sendMessage).toHaveBeenCalledTimes(2);
  expect(sendMessage.mock.calls[1]).toEqual(sendMessage.mock.calls[0]);
});

it("says why a refused message will not go, without offering to try again", async () => {
  const sendMessage = vi.fn().mockRejectedValue(new ApiError(409, "x", "conversation_blocked"));
  const { user } = talk({ conversationMessages: async () => page([]), sendMessage });
  await send(user, "네");
  expect(await screen.findByText(/차단된 대화입니다/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "다시 보내기" })).toBeNull();
});

it("marks as read only what someone who answers has seen", async () => {
  const conversationMessages = async () => page([message(1, "안녕하세요"), message(2, "네", true)]);
  const readConversation = vi.fn(async () => {});
  talk({ conversationMessages, readConversation }, false);
  await waitFor(() => expect(log()).toContain("안녕하세요"));
  expect(readConversation).not.toHaveBeenCalled();
  expect(screen.queryByRole("textbox")).toBeNull();
  cleanup();
  talk({ conversationMessages, readConversation });
  await waitFor(() => expect(readConversation).toHaveBeenCalledExactlyOnceWith(id(70), 1));
});

it("shows no conversation until the member agrees again, and no field in a closed one", async () => {
  talk({ conversationMessages: async () => Promise.reject(new ApiError(403, "x", "consent_required")) });
  expect(await screen.findByText(/회원이 다시 동의할 때까지/)).toBeTruthy();
  expect(screen.queryByRole("textbox")).toBeNull();
  cleanup();
  talk({ conversationMessages: async () => page([message(1, "안녕하세요")], { state: "closed" }) });
  expect(await screen.findByText(/닫힌 대화입니다/)).toBeTruthy();
  expect(screen.queryByRole("textbox")).toBeNull();
});

it("takes back one's own message of the last day after asking, and shows what others took back since", async () => {
  const now = new Date().toISOString();
  const conversationMessages = vi
    .fn()
    .mockResolvedValueOnce(
      page([
        { ...message(1, "합성: 계좌를 보냈어요"), photos: [{ photo_id: id(80), width: 1200, height: 900 }] },
        { ...message(2, "합성: 동료의 글", true), by_me: false, sent_at: now },
        message(3, "합성: 어제보다 앞의 글", true),
        { ...message(4, "합성: 잘못 보낸 글", true), sent_at: now },
      ]),
    )
    .mockResolvedValue(page([], { unsent: [1] }));
  const takeBackMessage = vi.fn(async () => {});
  const conversationPhoto = (_: string, photo: string, size: string) => `/${photo}/${size}`;
  const { user, again } = talk({ conversationMessages, takeBackMessage, conversationPhoto });
  const photo = await screen.findByRole("button", { name: "사진 크게 보기" });
  expect(photo.querySelector("img")?.getAttribute("src")).toBe(`/${id(80)}/small`);
  await again();
  await waitFor(() => expect(log()).not.toContain("계좌를 보냈어요"));
  expect(log()).toContain("지운 글이에요");
  expect(screen.queryByRole("button", { name: "사진 크게 보기" })).toBeNull();
  // Only the last of the four may be taken back.
  await user.click(screen.getByRole("button", { name: /이 글에서 할 일/ }));
  await user.click(await screen.findByRole("menuitem", { name: "지우기" }));
  await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "지우기" }));
  await waitFor(() => expect(log()).not.toContain("잘못 보낸 글"));
  expect(takeBackMessage).toHaveBeenCalledExactlyOnceWith(id(70), 4);
  expect(log()).toContain("동료의 글");
});

it("offers nobody who only watches to take a message back, and says in words a message with none of its own", async () => {
  const visit = { number: 1, starts_at: "2026-12-28T05:00:00Z" };
  const conversationMessages = async () =>
    page([
      { ...message(1, "합성: 정문 앞", true), sent_at: new Date().toISOString(), visit: { ...visit, step: "proposed" } },
      { ...message(2, ""), visit: { ...visit, step: "agreed" } },
      { ...message(3, ""), listing: { listing_id: id(2), address: null, category: "factory", photo: null, published: false } },
    ]);
  talk({ conversationMessages }, false);
  await waitFor(() => expect(log()).toContain("2026. 12. 28. 오후 2:00합성: 정문 앞"));
  expect(log()).toContain("방문 약속 수락: 2026. 12. 28. 오후 2:00");
  expect(log()).toContain("매물: 주소 모름 공장");
  expect(screen.queryByRole("button", { name: /이 글에서 할 일/ })).toBeNull();
});

const soon = new Date(Date.now() + 3 * 86_400_000).toISOString();
const proposal = (number: number, place: string, mine = false): ConversationMessage => ({
  ...message(number, place, mine),
  visit: { number, starts_at: soon, step: "proposed" },
});
const visitOf = (number: number, state: "proposed" | "agreed" | "cancelled" | "changed") => ({ number, starts_at: soon, state });

it("lets staff accept the other side's visit, which then stands above the conversation until it is called off", async () => {
  let state: "proposed" | "agreed" | "cancelled" = "proposed";
  const conversationMessages = async () => page([proposal(1, "합성: 정문 앞")], { visits: [visitOf(1, state)] });
  const answerVisit = vi.fn(async (_id: string, _number: number, answer: string) => {
    state = answer === "agree" ? "agreed" : "cancelled";
  });
  const { user } = talk({ conversationMessages, answerVisit });
  expect(await screen.findByRole("button", { name: "거절" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "수락" }));
  expect(answerVisit).toHaveBeenLastCalledWith(id(70), 1, "agree");
  expect(await screen.findByText(/^방문 약속: /)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "수락" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "약속 취소" }));
  await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "약속 취소" }));
  await waitFor(() => expect(screen.queryByText(/^방문 약속: /)).toBeNull());
  expect(answerVisit).toHaveBeenLastCalledWith(id(70), 1, "cancel");
  expect(log()).toContain("취소됨");
});

it("offers no answer to one's own side's proposal but to call it off, and none at all to who only watches", async () => {
  const conversationMessages = async () => page([proposal(1, "합성: 정문 앞", true)], { visits: [visitOf(1, "proposed")] });
  talk({ conversationMessages });
  expect(await screen.findByRole("button", { name: "제안 취소" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "수락" })).toBeNull();
  cleanup();
  talk({ conversationMessages }, false);
  await screen.findByText("합성: 정문 앞");
  expect(screen.queryByRole("button", { name: "제안 취소" })).toBeNull();
});

it("proposes a visit once a day, a time and a place are written", async () => {
  vi.setSystemTime("2026-12-10T03:00:00Z");
  const proposeVisit = vi.fn(async () => {});
  const { user } = talk({ conversationMessages: async () => page([message(1, "안녕하세요")]), proposeVisit });
  await user.click(await screen.findByRole("button", { name: "더 보내기" }));
  await user.click(await screen.findByRole("menuitem", { name: "방문 약속 제안" }));
  const dialog = within(await screen.findByRole("alertdialog"));
  await user.click(dialog.getByRole("button", { name: "제안하기" }));
  expect(proposeVisit).not.toHaveBeenCalled();
  await user.click(within(dialog.getByRole("group", { name: "날짜" })).getByRole("button"));
  await user.click(await screen.findByRole("button", { name: /12월 14일/ }));
  await user.type(dialog.getByRole("textbox", { name: "만날 곳" }), " 합성: 정문 앞 ");
  await user.click(dialog.getByRole("button", { name: "제안하기" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(proposeVisit).toHaveBeenCalledExactlyOnceWith(id(70), { starts_at: "2026-12-14T01:00:00.000Z", place: "합성: 정문 앞" });
});

it("shows what a message answers", async () => {
  const reply_to = { number: 1, mine: true, text: "합성: 언제가 좋으세요?", photos: 0, listing: false, unsent: false };
  talk({ conversationMessages: async () => page([{ ...message(2, "합성: 토요일이요"), reply_to }]) });
  await waitFor(() => expect(log()).toContain("우리 쪽에게 답장합성: 언제가 좋으세요?합성: 토요일이요"));
});

it("lists the conversations by who and what, and asks for the unread ones", async () => {
  const request = { request_id: id(41), number: 1041, purpose: "own_use" } as unknown as Conversation["request"];
  const conversations = vi.fn(async () => ({
    items: [
      talked({ unread: 2 }),
      talked({ conversation_id: id(71), listing: null, request, other: { kind: "member", name: null, changed_at: null, changed_to: null }, last_message: { text: null, photos: 0, unsent: false, visit: null, listing: false, mine: false, sent_at: "2026-12-24T01:02:00Z" } }),
    ],
    next_page_token: null,
  }));
  const { user } = show((client) => <TalksPage client={client} me={ME} />, { conversations });
  const row = (name: string) => within(screen.getByRole("link", { name }).closest("tr") as HTMLElement);
  await screen.findByRole("link", { name: "느린고래" });
  expect(screen.getByRole("link", { name: "느린고래" }).getAttribute("href")).toBe(`#/talks/${id(70)}`);
  for (const text of ["가람시 솔안리 300 공장", "매물을 물어본 분", "네, 볼 수 있어요"]) expect(row("느린고래").getByText(text)).toBeTruthy();
  expect(screen.getByRole("link", { name: "의뢰한 회원" }).getAttribute("href")).toBe(`#/deals/${id(41)}`);
  expect(row("의뢰한 회원").getByText(/다시 동의할 때까지/)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: /모두 글$|글 모두/ }));
  await user.click(screen.getByRole("option", { name: "안 읽은 것만" }));
  await waitFor(() => expect(conversations).toHaveBeenLastCalledWith({ unread: true, mine: false, after: undefined }));
});

it("opens a conversation beside the listing it is about", async () => {
  show((client) => <TalkPage client={client} conversationId={id(70)} me={ME} />, {
    conversation: async () =>
      talked({
        for_a_buyer: true,
        request: { request_id: id(41), number: 1041, purpose: "own_use" } as unknown as Conversation["request"],
        other: { kind: "member", name: "느린고래", changed_at: "2026-12-24T01:02:00Z", changed_to: null },
      }),
    conversationMessages: async () => page([message(1, "안녕하세요")]),
  });
  expect(await screen.findByRole("heading", { name: "느린고래" })).toBeTruthy();
  expect(screen.getByRole("link", { name: /가람시 솔안리 300 공장/ }).getAttribute("href")).toBe(`https://site.example.test/listings/${id(2)}`);
  expect(screen.getByRole("link", { name: "매수 의뢰 1041" }).getAttribute("href")).toBe(`#/deals/${id(41)}`);
  expect(screen.getByText(/^매물을 올린 분/)).toBeTruthy();
  expect(screen.getByText(/12월 24일에 상대 쪽의 담당하는 분이 바뀌었습니다/)).toBeTruthy();
});
