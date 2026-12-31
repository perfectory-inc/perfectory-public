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
  can: [],
  csrf: "x",
  gongzzang: "https://site.example.test",
  photos: "https://api.example.test",
  ends_in_seconds: 1800,
};
const message = (number: number, text: string, mine = false): ConversationMessage => ({
  number,
  text,
  mine,
  by_me: mine,
  idempotency_key: null,
  author: null,
  photos: [],
  unsent: false,
  unsend_until: null,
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
      <QueryClientProvider client={queries}>{screenOf({ readConversation: async () => {}, sayTyping: async () => {}, conversationNews: () => new Promise(() => {}), ...client } as unknown as DawneerClient)}</QueryClientProvider>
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
  const { user } = talk({ conversationMessages, sendMessage: async () => message(3, "언제 볼까요", true) });
  await send(user, "언제 볼까요");
  await waitFor(() => expect(log()).toContain("언제 볼까요"));
  // Asked at once, since no news is heard here, and from the last one that was read, not from its own.
  await waitFor(() => expect(conversationMessages).toHaveBeenNthCalledWith(2, id(70), { after: 1 }));
  await waitFor(() => expect(log()).toMatch(/안녕하세요.*토요일도 되나요.*언제 볼까요.*읽음/s));
  expect(log().match(/언제 볼까요/g)).toHaveLength(1);
});

it("asks for nothing when a side only read, and shows that the member did", async () => {
  const news = new TransformStream<string, string>();
  const said = news.writable.getWriter();
  const reads = (mine: boolean) =>
    said.write(`event: conversation\ndata: ${JSON.stringify({ conversation_id: id(70), read: { mine, number: 2 } })}\n\n`);
  const conversationMessages = vi.fn(async () => page([message(1, "안녕하세요"), message(2, "네", true)]));
  const conversationNews = vi.fn(async (_since: string) => new Response(news.readable.pipeThrough(new TextEncoderStream())));
  talk({ conversationMessages, conversationNews });
  await waitFor(() => expect(log()).toContain("안녕하세요"));
  expect(conversationNews.mock.calls[0]?.[0]).toMatch(/^\?read_ms_ago=\d+$/);
  await said.write("event: still\ndata: {}\n\n");
  await reads(true);
  expect(log()).not.toContain("읽음");
  await reads(false);
  await waitFor(() => expect(log()).toContain("읽음"));
  expect(conversationMessages).toHaveBeenCalledTimes(1);
});

it("reads the conversation again as soon as its news comes, and not for another's", async () => {
  const news = new TransformStream<string, string>();
  const said = news.writable.getWriter();
  const changed = (n: number) => said.write(`event: conversation\ndata: ${JSON.stringify({ conversation_id: id(n) })}\nid: ${n}\n\n`);
  const conversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([message(1, "안녕하세요")]))
    .mockResolvedValueOnce(page([message(2, "토요일도 되나요")]));
  talk({ conversationMessages, conversationNews: async () => new Response(news.readable.pipeThrough(new TextEncoderStream())) });
  await waitFor(() => expect(log()).toContain("안녕하세요"));
  await changed(71);
  expect(conversationMessages).toHaveBeenCalledTimes(1);
  await changed(70);
  await waitFor(() => expect(log()).toContain("토요일도 되나요"));
  expect(conversationMessages).toHaveBeenCalledTimes(2);
});

it("shows that the member types until their message comes, and says that an agent types", async () => {
  const news = new TransformStream<string, string>();
  const said = news.writable.getWriter();
  const says = (event: string) => said.write(`event: ${event}\ndata: ${JSON.stringify({ conversation_id: id(70) })}\n\n`);
  const conversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([message(1, "안녕하세요")]))
    .mockResolvedValueOnce(page([message(2, "토요일도 되나요")]));
  const sayTyping = vi.fn(async () => {});
  const { user } = talk({ conversationMessages, sayTyping, conversationNews: async () => new Response(news.readable.pipeThrough(new TextEncoderStream())) });
  await waitFor(() => expect(log()).toContain("안녕하세요"));
  await says("typing");
  expect(await screen.findByText("의뢰한 회원 입력 중")).toBeTruthy();
  await says("conversation");
  await waitFor(() => expect(log()).toContain("토요일도 되나요"));
  expect(screen.queryByText("의뢰한 회원 입력 중")).toBeNull();
  expect(sayTyping).not.toHaveBeenCalled();
  await user.type(await field(), "네");
  expect(sayTyping.mock.calls).toEqual([[id(70)]]);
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

it("sends picked photos without words, uploading each once however often it is tried", async () => {
  vi.stubGlobal("createImageBitmap", async (file: File) => {
    if (!file.type.startsWith("image/")) throw new Error("not a picture");
    return { width: 4, height: 3, close: () => {} };
  });
  const uploadConversationPhoto = vi.fn(async () => ({ photo_id: id(9), width: 4, height: 3 }));
  const sendMessage = vi
    .fn()
    .mockRejectedValueOnce(new Error("offline"))
    .mockRejectedValueOnce(new ApiError(422, "x", "photo_not_ready"))
    .mockResolvedValueOnce({ ...message(1, "", true), photos: [{ photo_id: id(9), width: 4, height: 3 }] });
  const { user } = talk({ conversationMessages: async () => page([]), uploadConversationPhoto, sendMessage });
  await field();
  const files = [new File(["jpeg"], "마당.jpg", { type: "image/jpeg" }), new File(["text"], "글.txt", { type: "text/plain" })];
  await userEvent.setup({ applyAccept: false }).upload(screen.getByLabelText("보낼 사진"), files);
  expect(await screen.findByText(/신분증, 통장, 계약서는/)).toBeTruthy();
  await waitFor(() => expect(within(screen.getByRole("list", { name: "고른 사진" })).getAllByRole("listitem")).toHaveLength(1));
  await user.click(screen.getByRole("button", { name: "보내기" }));
  const again = () => screen.findByRole("button", { name: "다시 보내기" });
  await user.click(await again());
  await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(2));
  expect(uploadConversationPhoto).toHaveBeenCalledTimes(1);
  // The service threw it away meanwhile.
  await user.click(await again());
  await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(3));
  expect(uploadConversationPhoto).toHaveBeenCalledTimes(2);
  expect(sendMessage).toHaveBeenLastCalledWith(id(70), expect.any(String), "", undefined, [id(9)]);
  await waitFor(() => expect(screen.queryByRole("button", { name: "다시 보내기" })).toBeNull());
  // Its own picture stays, not fetched once more.
  expect(document.querySelector(".chat__image")?.getAttribute("src")).toMatch(/^blob:/);
  vi.unstubAllGlobals();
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
  const until = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString();
  const conversationMessages = vi
    .fn()
    .mockResolvedValueOnce(
      page([
        { ...message(1, "합성: 계좌를 보냈어요"), photos: [{ photo_id: id(80), width: 1200, height: 900 }] },
        { ...message(2, "합성: 동료의 글", true), by_me: false },
        { ...message(3, "합성: 어제보다 앞의 글", true), unsend_until: until(-1) },
        { ...message(4, "합성: 잘못 보낸 글", true), unsend_until: until(1) },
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
  const menus = screen.getAllByRole("button", { name: /이 글에서 할 일/ });
  for (const menu of menus.slice(0, -1)) {
    await user.click(menu);
    expect((await screen.findAllByRole("menuitem")).map((item) => item.textContent)).toEqual(["답장"]);
    await user.keyboard("{Escape}");
  }
  await user.click(menus.at(-1) as HTMLElement);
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
      { ...message(1, "합성: 정문 앞", true), unsend_until: new Date(Date.now() + 3_600_000).toISOString(), visit: { ...visit, step: "proposed" } },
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

it("answers a message, and forgets what it said when it is taken back meanwhile", async () => {
  const conversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([message(1, "합성: 언제가 좋으세요?")]))
    .mockResolvedValue(page([]));
  const sendMessage = vi.fn().mockRejectedValue(new ApiError(404, "x", "no_such_message"));
  const { user, again } = talk({ conversationMessages, sendMessage });
  const answer = async () => {
    await user.click(await screen.findByRole("button", { name: /이 글에서 할 일/ }));
    await user.click(await screen.findByRole("menuitem", { name: "답장" }));
  };
  await answer();
  await send(user, "토요일이요");
  expect(sendMessage).toHaveBeenCalledExactlyOnceWith(id(70), expect.any(String), "토요일이요", 1, []);
  expect(await screen.findByText("답하려던 글이 지워져 보낼 수 없습니다.")).toBeTruthy();
  await answer();
  expect(screen.getByRole("button", { name: "답장 그만두기" })).toBeTruthy();
  conversationMessages.mockResolvedValue(page([], { unsent: [1] }));
  await again();
  await waitFor(() => expect(screen.queryByRole("button", { name: "답장 그만두기" })).toBeNull());
  expect(document.body.textContent).not.toContain("언제가 좋으세요");
});

it("forgets in an answer what the answered message said, once it is taken back", async () => {
  const reply_to = { number: 1, mine: false, text: "합성: 계좌예요", photos: 0, listing: false, unsent: false };
  const conversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([{ ...message(2, "합성: 네", true), reply_to }]))
    .mockResolvedValue(page([], { unsent: [1] }));
  const { again } = talk({ conversationMessages });
  await waitFor(() => expect(log()).toContain("계좌예요"));
  await again();
  await waitFor(() => expect(log()).toContain("의뢰한 회원에게 답장지운 글이에요"));
  expect(log()).not.toContain("계좌예요");
});

it("finds the messages that hold a word, the newest first, and opens one among those around it", async () => {
  const conversationMessages = vi.fn(async () => page([message(1, "안녕하세요")]));
  const searchMessages = vi.fn(async () => ({ messages: [message(12, "합성: 전기 용량이요"), message(40, "합성: 전기는 300kW 예요", true)], more: false }));
  const { user } = talk({ conversationMessages, searchMessages });
  await user.type(await screen.findByRole("searchbox", { name: "이 대화에서 찾기" }), "전기{Enter}");
  expect(await screen.findByText("찾은 글 2개")).toBeTruthy();
  expect(searchMessages).toHaveBeenCalledExactlyOnceWith(id(70), "전기");
  const rows = screen.getAllByRole("button", { name: /전기/ });
  expect(rows.map((row) => row.textContent)).toEqual([expect.stringMatching(/300kW.*우리 쪽/), expect.stringMatching(/용량이요.*의뢰한 회원/)]);
  await user.click(rows[1] as HTMLElement);
  expect(await screen.findByText(/^찾은 글: 의뢰한 회원/)).toBeTruthy();
  expect(conversationMessages).toHaveBeenLastCalledWith(id(70), { before: 38 });
  await user.click(screen.getByRole("button", { name: "찾은 글" }));
  expect(await screen.findByText("찾은 글 2개")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "지우기" }));
  await waitFor(() => expect(log()).toContain("안녕하세요"));
});

it("puts what staff often write in the field without sending it, and changes the list whole", async () => {
  let texts = ["합성: 확인하고 연락드리겠습니다", "합성: 감사합니다"];
  const savedReplies = vi.fn(async () => ({ texts }));
  const changeSavedReplies = vi.fn(async (now: string[]) => {
    texts = now;
    return { texts };
  });
  const sendMessage = vi.fn();
  const { user } = talk({ conversationMessages: async () => page([]), savedReplies, changeSavedReplies, sendMessage });
  await user.type(await field(), "안녕하세요.");
  expect(savedReplies).not.toHaveBeenCalled();
  const open = async () => {
    await user.click(screen.getByRole("button", { name: "더 보내기" }));
    await user.click(await screen.findByRole("menuitem", { name: "자주 쓰는 말" }));
  };
  await open();
  await user.click(await screen.findByRole("button", { name: /감사합니다/ }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect((await field()).value).toBe("안녕하세요.\n합성: 감사합니다");
  expect(sendMessage).not.toHaveBeenCalled();

  await open();
  await user.click(await screen.findByRole("button", { name: "고치기" }));
  expect(screen.getByText(/회원의 이름이나 전화번호는 적지 마세요/)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "1번째 말 빼기" }));
  await user.click(screen.getByRole("button", { name: "하나 더 적기" }));
  await user.type(screen.getByRole("textbox", { name: "2번째 말" }), " 합성: 내일 뵙겠습니다 ");
  await user.click(screen.getByRole("button", { name: "하나 더 적기" }));
  await user.click(screen.getByRole("button", { name: "저장" }));
  expect(await screen.findByRole("button", { name: "고치기" })).toBeTruthy();
  expect(changeSavedReplies).toHaveBeenCalledExactlyOnceWith(["합성: 감사합니다", "합성: 내일 뵙겠습니다"]);
  expect(screen.queryByRole("button", { name: /확인하고/ })).toBeNull();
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
  expect(screen.getByRole("link", { name: "느린고래" }).getAttribute("href")).toBe(`/talks/${id(70)}`);
  for (const text of ["가람시 솔안리 300 공장", "매물을 물어본 분", "네, 볼 수 있어요"]) expect(row("느린고래").getByText(text)).toBeTruthy();
  expect(screen.getByRole("link", { name: "의뢰한 회원" }).getAttribute("href")).toBe(`/deals/${id(41)}`);
  expect(row("의뢰한 회원").getByText(/다시 동의할 때까지/)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: /모두 글$|글 모두/ }));
  await user.click(screen.getByRole("option", { name: "안 읽은 것만" }));
  await waitFor(() => expect(conversations).toHaveBeenLastCalledWith({ unread: true, mine: false, after: undefined }));
  await user.type(screen.getByRole("searchbox", { name: "이름, 주소, 의뢰 번호" }), " 솔안리 {Enter}");
  await waitFor(() => expect(conversations).toHaveBeenLastCalledWith({ unread: true, mine: false, q: "솔안리", after: undefined }));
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
  expect(screen.getByRole("link", { name: "매수 의뢰 1041" }).getAttribute("href")).toBe(`/deals/${id(41)}`);
  expect(screen.getByText(/^매물을 올린 분/)).toBeTruthy();
  expect(screen.getByText(/12월 24일에 상대 쪽의 담당하는 분이 바뀌었습니다/)).toBeTruthy();
});

it("reads again the one conversation that changed, and the whole list when it was picked by something", async () => {
  const news = new TransformStream<string, string>();
  const said = news.writable.getWriter();
  const changed = (n: number) => said.write(`event: conversation\ndata: ${JSON.stringify({ conversation_id: id(n) })}\nid: ${n}\n\n`);
  const other = talked({ conversation_id: id(71), other: { kind: "member", name: "빠른거북", changed_at: null, changed_to: null } });
  const conversations = vi.fn(async () => ({ items: [talked({}), other], next_page_token: null }));
  const last = other.last_message;
  const conversation = vi.fn(async () => ({ ...other, unread: 2, last_message: last && { ...last, text: "토요일도 되나요", sent_at: "2026-12-24T02:00:00Z" } }));
  const { user } = show((client) => <TalksPage client={client} me={ME} />, { conversations, conversation, conversationNews: async () => new Response(news.readable.pipeThrough(new TextEncoderStream())) });
  await screen.findByText("빠른거북");
  await changed(71);
  expect(await screen.findByText("토요일도 되나요")).toBeTruthy();
  expect(screen.getAllByRole("rowheader").map((each) => each.textContent)).toEqual([expect.stringContaining("빠른거북"), expect.stringContaining("느린고래")]);
  expect([conversations.mock.calls.length, conversation.mock.calls]).toEqual([1, [[id(71)]]]);

  await user.type(screen.getByRole("searchbox"), "거북{Enter}");
  await waitFor(() => expect(conversations).toHaveBeenCalledTimes(2));
  await changed(71);
  await waitFor(() => expect(conversations).toHaveBeenCalledTimes(3));
  expect(conversation).toHaveBeenCalledTimes(1);
});
