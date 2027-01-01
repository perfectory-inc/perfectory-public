// @vitest-environment happy-dom
import type { Conversation, ConversationMessage, ConversationMessages } from "@perfectory/platform/member";
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import { saidKey } from "@perfectory/ui/talk";
import { type Asked, id, refused, serves, shows, staffWith } from "../testing/serves";
import { Talk } from "./Talk";
import { TalkPage, TalksPage } from "./TalkPages";

afterEach(() => void vi.useRealTimers());

const ME = staffWith("DealAgent");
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

type Answers = Parameters<typeof serves>[0];
const talk = (answers: Answers, acts = true) => {
  serves(answers);
  const queries = shows(<Talk id={id(70)} title="회원과의 대화" who="의뢰한 회원" acts={acts} />);
  return { user: userEvent.setup({ delay: null }), again: () => queries.refetchQueries({ queryKey: saidKey(id(70)) }) };
};
const path = { conversation_id: id(70) };
/** What a message is sent with. */
const sending = (body: object) => ({ path, headers: { "idempotency-key": expect.any(String) }, body });
/** The news the screen hears, and how the test says it. */
function news() {
  const stream = new TransformStream<string, string>();
  const said = stream.writable.getWriter();
  return {
    staffStream: () => new Response(stream.readable.pipeThrough(new TextEncoderStream())),
    says: (event: string, data: object) => said.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`),
  };
}
const field = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "보낼 글" });
const log = () => screen.getByRole("log", { name: /대화$/ }).textContent ?? "";
const send = async (user: ReturnType<typeof userEvent.setup>, text: string) => {
  await user.type(await field(), text);
  await user.click(screen.getByRole("button", { name: "보내기" }));
};

it("asks for what came before its own message too, when the two crossed", async () => {
  const staffConversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([message(1, "안녕하세요")]))
    .mockResolvedValueOnce(page([message(2, "토요일도 되나요"), message(3, "언제 볼까요", true)], { other_read: 3 }));
  const { user } = talk({ staffConversationMessages, staffSendMessage: async () => message(3, "언제 볼까요", true) });
  await send(user, "언제 볼까요");
  await waitFor(() => expect(log()).toContain("언제 볼까요"));
  // Asked at once, since no news is heard here, and from the last one that was read, not from its own.
  await waitFor(() => expect(staffConversationMessages).toHaveBeenNthCalledWith(2, { path, query: { after: "1" } }));
  await waitFor(() => expect(log()).toMatch(/안녕하세요.*토요일도 되나요.*언제 볼까요.*읽음/s));
  expect(log().match(/언제 볼까요/g)).toHaveLength(1);
});

it("asks for nothing when a side only read, and shows that the member did", async () => {
  const { staffStream, says } = news();
  const reads = (mine: boolean) => says("conversation", { conversation_id: id(70), read: { mine, number: 2 } });
  const staffConversationMessages = vi.fn(() => page([message(1, "안녕하세요"), message(2, "네", true)]));
  const stream = vi.fn(staffStream);
  talk({ staffConversationMessages, staffStream: stream });
  await waitFor(() => expect(log()).toContain("안녕하세요"));
  expect(stream.mock.calls).toEqual([[{ query: { read_ms_ago: expect.stringMatching(/^\d+$/) } }]]);
  await says("still", {});
  await reads(true);
  expect(log()).not.toContain("읽음");
  await reads(false);
  await waitFor(() => expect(log()).toContain("읽음"));
  expect(staffConversationMessages).toHaveBeenCalledTimes(1);
});

it("reads the conversation again as soon as its news comes, and not for another's", async () => {
  const { staffStream, says } = news();
  const changed = (n: number) => says("conversation", { conversation_id: id(n) });
  const staffConversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([message(1, "안녕하세요")]))
    .mockResolvedValueOnce(page([message(2, "토요일도 되나요")]));
  talk({ staffConversationMessages, staffStream });
  await waitFor(() => expect(log()).toContain("안녕하세요"));
  await changed(71);
  expect(staffConversationMessages).toHaveBeenCalledTimes(1);
  await changed(70);
  await waitFor(() => expect(log()).toContain("토요일도 되나요"));
  expect(staffConversationMessages).toHaveBeenCalledTimes(2);
});

it("shows that the member types until their message comes, and says that an agent types", async () => {
  const { staffStream, says } = news();
  const staffConversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([message(1, "안녕하세요")]))
    .mockResolvedValueOnce(page([message(2, "토요일도 되나요")]));
  const staffSayTyping = vi.fn();
  const { user } = talk({ staffConversationMessages, staffSayTyping, staffStream });
  await waitFor(() => expect(log()).toContain("안녕하세요"));
  await says("typing", path);
  expect(await screen.findByText("의뢰한 회원 입력 중")).toBeTruthy();
  await says("conversation", path);
  await waitFor(() => expect(log()).toContain("토요일도 되나요"));
  expect(screen.queryByText("의뢰한 회원 입력 중")).toBeNull();
  expect(staffSayTyping).not.toHaveBeenCalled();
  await user.type(await field(), "네");
  expect(staffSayTyping.mock.calls).toEqual([[{ path }]]);
});

it("sends a message that did not go again with the same key", async () => {
  const staffSendMessage = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(message(1, "네", true));
  const { user } = talk({ staffConversationMessages: () => page([]), staffSendMessage });
  await send(user, "네");
  await user.click(await screen.findByRole("button", { name: "다시 보내기" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "다시 보내기" })).toBeNull());
  expect(staffSendMessage).toHaveBeenCalledTimes(2);
  expect(staffSendMessage.mock.calls[1]).toEqual(staffSendMessage.mock.calls[0]);
});

it("sends picked photos without words, uploading each once however often it is tried", async () => {
  vi.stubGlobal("createImageBitmap", async (file: File) => {
    if (!file.type.startsWith("image/")) throw new Error("not a picture");
    return { width: 4, height: 3, close: () => {} };
  });
  const staffUploadConversationPhoto = vi.fn(() => ({ photo_id: id(9), width: 4, height: 3 }));
  const staffSendMessage = vi
    .fn()
    .mockRejectedValueOnce(new Error("offline"))
    .mockRejectedValueOnce(refused(422, "photo_not_ready"))
    .mockResolvedValueOnce({ ...message(1, "", true), photos: [{ photo_id: id(9), width: 4, height: 3 }] });
  const { user } = talk({ staffConversationMessages: () => page([]), staffUploadConversationPhoto, staffSendMessage });
  await field();
  const files = [new File(["jpeg"], "마당.jpg", { type: "image/jpeg" }), new File(["text"], "글.txt", { type: "text/plain" })];
  await userEvent.setup({ applyAccept: false }).upload(screen.getByLabelText("보낼 사진"), files);
  expect(await screen.findByText(/신분증, 통장, 계약서는/)).toBeTruthy();
  await waitFor(() => expect(within(screen.getByRole("list", { name: "고른 사진" })).getAllByRole("listitem")).toHaveLength(1));
  await user.click(screen.getByRole("button", { name: "보내기" }));
  const again = () => screen.findByRole("button", { name: "다시 보내기" });
  await user.click(await again());
  await waitFor(() => expect(staffSendMessage).toHaveBeenCalledTimes(2));
  expect(staffUploadConversationPhoto).toHaveBeenCalledTimes(1);
  // The service threw it away meanwhile.
  await user.click(await again());
  await waitFor(() => expect(staffSendMessage).toHaveBeenCalledTimes(3));
  expect(staffUploadConversationPhoto).toHaveBeenCalledTimes(2);
  expect(staffSendMessage).toHaveBeenLastCalledWith(sending({ text: "", photo_ids: [id(9)] }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "다시 보내기" })).toBeNull());
  // Its own picture stays, not fetched once more.
  expect(document.querySelector(".chat__image")?.getAttribute("src")).toMatch(/^blob:/);
  vi.unstubAllGlobals();
});

it("says why a refused message will not go, without offering to try again", async () => {
  const staffSendMessage = vi.fn().mockRejectedValue(refused(409, "conversation_blocked"));
  const { user } = talk({ staffConversationMessages: () => page([]), staffSendMessage });
  await send(user, "네");
  expect(await screen.findByText(/차단된 대화입니다/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "다시 보내기" })).toBeNull();
});

it("marks as read only what someone who answers has seen", async () => {
  const staffConversationMessages = () => page([message(1, "안녕하세요"), message(2, "네", true)]);
  const staffReadConversation = vi.fn();
  talk({ staffConversationMessages, staffReadConversation }, false);
  await waitFor(() => expect(log()).toContain("안녕하세요"));
  expect(staffReadConversation).not.toHaveBeenCalled();
  expect(screen.queryByRole("textbox")).toBeNull();
  cleanup();
  talk({ staffConversationMessages, staffReadConversation });
  await waitFor(() => expect(staffReadConversation).toHaveBeenCalledExactlyOnceWith({ path, body: { number: 1 } }));
});

it("shows no conversation until the member agrees again, and no field in a closed one", async () => {
  talk({ staffConversationMessages: async () => Promise.reject(refused(403, "consent_required")) });
  expect(await screen.findByText(/회원이 다시 동의할 때까지/)).toBeTruthy();
  expect(screen.queryByRole("textbox")).toBeNull();
  cleanup();
  talk({ staffConversationMessages: () => page([message(1, "안녕하세요")], { state: "closed" }) });
  expect(await screen.findByText(/닫힌 대화입니다/)).toBeTruthy();
  expect(screen.queryByRole("textbox")).toBeNull();
});

it("takes back one's own message of the last day after asking, and shows what others took back since", async () => {
  const until = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString();
  const staffConversationMessages = vi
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
  const staffUnsendMessage = vi.fn();
  const { user, again } = talk({ staffConversationMessages, staffUnsendMessage });
  const photo = await screen.findByRole("button", { name: "사진 크게 보기" });
  expect(photo.querySelector("img")?.getAttribute("src")).toBe(`/api/platform/v1/staff/conversations/${id(70)}/photos/${id(80)}?size=small`);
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
  expect(staffUnsendMessage).toHaveBeenCalledExactlyOnceWith({ path: { ...path, number: "4" } });
  expect(log()).toContain("동료의 글");
});

it("offers nobody who only watches to take a message back, and says in words a message with none of its own", async () => {
  const visit = { number: 1, starts_at: "2026-12-28T05:00:00Z" };
  const staffConversationMessages = () =>
    page([
      { ...message(1, "합성: 정문 앞", true), unsend_until: new Date(Date.now() + 3_600_000).toISOString(), visit: { ...visit, step: "proposed" } },
      { ...message(2, ""), visit: { ...visit, step: "agreed" } },
      { ...message(3, ""), listing: { listing_id: id(2), address: null, category: "factory", photo: null, published: false } },
    ]);
  talk({ staffConversationMessages }, false);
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
  const staffConversationMessages = () => page([proposal(1, "합성: 정문 앞")], { visits: [visitOf(1, state)] });
  const staffAgreeVisit = vi.fn(() => {
    state = "agreed";
  });
  const staffCancelVisit = vi.fn(() => {
    state = "cancelled";
  });
  const { user } = talk({ staffConversationMessages, staffAgreeVisit, staffCancelVisit });
  expect(await screen.findByRole("button", { name: "거절" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "수락" }));
  expect(staffAgreeVisit).toHaveBeenCalledExactlyOnceWith({ path: { ...path, number: "1" } });
  expect(await screen.findByText(/^방문 약속: /)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "수락" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "약속 취소" }));
  await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "약속 취소" }));
  await waitFor(() => expect(screen.queryByText(/^방문 약속: /)).toBeNull());
  expect(staffCancelVisit).toHaveBeenCalledExactlyOnceWith({ path: { ...path, number: "1" } });
  expect(log()).toContain("취소됨");
});

it("offers no answer to one's own side's proposal but to call it off, and none at all to who only watches", async () => {
  const staffConversationMessages = () => page([proposal(1, "합성: 정문 앞", true)], { visits: [visitOf(1, "proposed")] });
  talk({ staffConversationMessages });
  expect(await screen.findByRole("button", { name: "제안 취소" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "수락" })).toBeNull();
  cleanup();
  talk({ staffConversationMessages }, false);
  await screen.findByText("합성: 정문 앞");
  expect(screen.queryByRole("button", { name: "제안 취소" })).toBeNull();
});

it("proposes a visit once a day, a time and a place are written", async () => {
  vi.setSystemTime("2026-12-10T03:00:00Z");
  const staffProposeVisit = vi.fn();
  const { user } = talk({ staffConversationMessages: () => page([message(1, "안녕하세요")]), staffProposeVisit });
  await user.click(await screen.findByRole("button", { name: "더 보내기" }));
  await user.click(await screen.findByRole("menuitem", { name: "방문 약속 제안" }));
  const dialog = within(await screen.findByRole("alertdialog"));
  await user.click(dialog.getByRole("button", { name: "제안하기" }));
  expect(staffProposeVisit).not.toHaveBeenCalled();
  await user.click(within(dialog.getByRole("group", { name: "날짜" })).getByRole("button"));
  await user.click(await screen.findByRole("button", { name: /12월 14일/ }));
  await user.type(dialog.getByRole("textbox", { name: "만날 곳" }), " 합성: 정문 앞 ");
  await user.click(dialog.getByRole("button", { name: "제안하기" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(staffProposeVisit).toHaveBeenCalledExactlyOnceWith(sending({ starts_at: "2026-12-14T01:00:00.000Z", place: "합성: 정문 앞" }));
});

it("shows what a message answers", async () => {
  const reply_to = { number: 1, mine: true, text: "합성: 언제가 좋으세요?", photos: 0, listing: false, unsent: false };
  talk({ staffConversationMessages: () => page([{ ...message(2, "합성: 토요일이요"), reply_to }]) });
  await waitFor(() => expect(log()).toContain("우리 쪽에게 답장합성: 언제가 좋으세요?합성: 토요일이요"));
});

it("answers a message, and forgets what it said when it is taken back meanwhile", async () => {
  const staffConversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([message(1, "합성: 언제가 좋으세요?")]))
    .mockResolvedValue(page([]));
  const staffSendMessage = vi.fn().mockRejectedValue(refused(404, "no_such_message"));
  const { user, again } = talk({ staffConversationMessages, staffSendMessage });
  const answer = async () => {
    await user.click(await screen.findByRole("button", { name: /이 글에서 할 일/ }));
    await user.click(await screen.findByRole("menuitem", { name: "답장" }));
  };
  await answer();
  await send(user, "토요일이요");
  expect(staffSendMessage).toHaveBeenCalledExactlyOnceWith(sending({ text: "토요일이요", photo_ids: [], reply_to: 1 }));
  expect(await screen.findByText("답하려던 글이 지워져 보낼 수 없습니다.")).toBeTruthy();
  await answer();
  expect(screen.getByRole("button", { name: "답장 그만두기" })).toBeTruthy();
  staffConversationMessages.mockResolvedValue(page([], { unsent: [1] }));
  await again();
  await waitFor(() => expect(screen.queryByRole("button", { name: "답장 그만두기" })).toBeNull());
  expect(document.body.textContent).not.toContain("언제가 좋으세요");
});

it("forgets in an answer what the answered message said, once it is taken back", async () => {
  const reply_to = { number: 1, mine: false, text: "합성: 계좌예요", photos: 0, listing: false, unsent: false };
  const staffConversationMessages = vi
    .fn()
    .mockResolvedValueOnce(page([{ ...message(2, "합성: 네", true), reply_to }]))
    .mockResolvedValue(page([], { unsent: [1] }));
  const { again } = talk({ staffConversationMessages });
  await waitFor(() => expect(log()).toContain("계좌예요"));
  await again();
  await waitFor(() => expect(log()).toContain("의뢰한 회원에게 답장지운 글이에요"));
  expect(log()).not.toContain("계좌예요");
});

it("finds the messages that hold a word, the newest first, and opens one among those around it", async () => {
  const staffConversationMessages = vi.fn(() => page([message(1, "안녕하세요")]));
  const staffSearchConversation = vi.fn(() => ({ messages: [message(12, "합성: 전기 용량이요"), message(40, "합성: 전기는 300kW 예요", true)], more: false }));
  const { user } = talk({ staffConversationMessages, staffSearchConversation });
  await user.type(await screen.findByRole("searchbox", { name: "이 대화에서 찾기" }), "전기{Enter}");
  expect(await screen.findByText("찾은 글 2개")).toBeTruthy();
  expect(staffSearchConversation).toHaveBeenCalledExactlyOnceWith({ path, query: { q: "전기" } });
  const rows = screen.getAllByRole("button", { name: /전기/ });
  expect(rows.map((row) => row.textContent)).toEqual([expect.stringMatching(/300kW.*우리 쪽/), expect.stringMatching(/용량이요.*의뢰한 회원/)]);
  await user.click(rows[1] as HTMLElement);
  expect(await screen.findByText(/^찾은 글: 의뢰한 회원/)).toBeTruthy();
  expect(staffConversationMessages).toHaveBeenLastCalledWith({ path, query: { before: "38" } });
  await user.click(screen.getByRole("button", { name: "찾은 글" }));
  expect(await screen.findByText("찾은 글 2개")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "지우기" }));
  await waitFor(() => expect(log()).toContain("안녕하세요"));
});

it("puts what staff often write in the field without sending it, and changes the list whole", async () => {
  let texts = ["합성: 확인하고 연락드리겠습니다", "합성: 감사합니다"];
  const staffSavedReplies = vi.fn(() => ({ texts }));
  const staffChangeSavedReplies = vi.fn(({ body }: Asked) => {
    ({ texts } = body as { texts: string[] });
    return { texts };
  });
  const staffSendMessage = vi.fn();
  const { user } = talk({ staffConversationMessages: () => page([]), staffSavedReplies, staffChangeSavedReplies, staffSendMessage });
  await user.type(await field(), "안녕하세요.");
  expect(staffSavedReplies).not.toHaveBeenCalled();
  const open = async () => {
    await user.click(screen.getByRole("button", { name: "더 보내기" }));
    await user.click(await screen.findByRole("menuitem", { name: "자주 쓰는 말" }));
  };
  await open();
  await user.click(await screen.findByRole("button", { name: /감사합니다/ }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect((await field()).value).toBe("안녕하세요.\n합성: 감사합니다");
  expect(staffSendMessage).not.toHaveBeenCalled();

  await open();
  await user.click(await screen.findByRole("button", { name: "고치기" }));
  expect(screen.getByText(/회원의 이름이나 전화번호는 적지 마세요/)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "1번째 말 빼기" }));
  await user.click(screen.getByRole("button", { name: "하나 더 적기" }));
  await user.type(screen.getByRole("textbox", { name: "2번째 말" }), " 합성: 내일 뵙겠습니다 ");
  await user.click(screen.getByRole("button", { name: "하나 더 적기" }));
  await user.click(screen.getByRole("button", { name: "저장" }));
  expect(await screen.findByRole("button", { name: "고치기" })).toBeTruthy();
  expect(staffChangeSavedReplies).toHaveBeenCalledExactlyOnceWith({ body: { texts: ["합성: 감사합니다", "합성: 내일 뵙겠습니다"] } });
  expect(screen.queryByRole("button", { name: /확인하고/ })).toBeNull();
});

it("lists the conversations by who and what, and asks for the unread ones", async () => {
  const request = { request_id: id(41), number: 1041, purpose: "own_use" } as unknown as Conversation["request"];
  const staffConversations = vi.fn(() => ({
    items: [
      talked({ unread: 2 }),
      talked({ conversation_id: id(71), listing: null, request, other: { kind: "member", name: null, changed_at: null, changed_to: null }, last_message: { text: null, photos: 0, unsent: false, visit: null, listing: false, mine: false, sent_at: "2026-12-24T01:02:00Z" } }),
    ],
    next_page_token: null,
  }));
  serves({ staffConversations });
  shows(<TalksPage me={ME} />);
  const user = userEvent.setup({ delay: null });
  const row = (name: string) => within(screen.getByRole("link", { name }).closest("tr") as HTMLElement);
  await screen.findByRole("link", { name: "느린고래" });
  expect(screen.getByRole("link", { name: "느린고래" }).getAttribute("href")).toBe(`/talks/${id(70)}`);
  for (const text of ["가람시 솔안리 300 공장", "매물을 물어본 분", "네, 볼 수 있어요"]) expect(row("느린고래").getByText(text)).toBeTruthy();
  expect(screen.getByRole("link", { name: "의뢰한 회원" }).getAttribute("href")).toBe(`/deals/${id(41)}`);
  expect(row("의뢰한 회원").getByText(/다시 동의할 때까지/)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: /모두 글$|글 모두/ }));
  await user.click(screen.getByRole("option", { name: "안 읽은 것만" }));
  await waitFor(() => expect(staffConversations).toHaveBeenLastCalledWith({ query: { unread: "true" } }));
  await user.type(screen.getByRole("searchbox", { name: "이름, 주소, 의뢰 번호" }), " 솔안리 {Enter}");
  await waitFor(() => expect(staffConversations).toHaveBeenLastCalledWith({ query: { unread: "true", q: "솔안리" } }));
});

it("opens a conversation beside the listing it is about", async () => {
  serves({
    staffConversation: () =>
      talked({
        for_a_buyer: true,
        request: { request_id: id(41), number: 1041, purpose: "own_use" } as unknown as Conversation["request"],
        other: { kind: "member", name: "느린고래", changed_at: "2026-12-24T01:02:00Z", changed_to: null },
      }),
    staffConversationMessages: () => page([message(1, "안녕하세요")]),
  });
  shows(<TalkPage conversationId={id(70)} me={ME} />);
  expect(await screen.findByRole("heading", { name: "느린고래" })).toBeTruthy();
  expect(screen.getByRole("link", { name: /가람시 솔안리 300 공장/ }).getAttribute("href")).toBe(`https://site.example.test/listings/${id(2)}`);
  expect(screen.getByRole("link", { name: "매수 의뢰 1041" }).getAttribute("href")).toBe(`/deals/${id(41)}`);
  expect(screen.getByText(/^매물을 올린 분/)).toBeTruthy();
  expect(screen.getByText(/12월 24일에 상대 쪽의 담당하는 분이 바뀌었습니다/)).toBeTruthy();
});

it("reads again the one conversation that changed, and the whole list when it was picked by something", async () => {
  const { staffStream, says } = news();
  const changed = (n: number) => says("conversation", { conversation_id: id(n) });
  const other = talked({ conversation_id: id(71), other: { kind: "member", name: "빠른거북", changed_at: null, changed_to: null } });
  const staffConversations = vi.fn(() => ({ items: [talked({}), other], next_page_token: null }));
  const last = other.last_message;
  const staffConversation = vi.fn(() => ({ ...other, unread: 2, last_message: last && { ...last, text: "토요일도 되나요", sent_at: "2026-12-24T02:00:00Z" } }));
  serves({ staffConversations, staffConversation, staffStream });
  shows(<TalksPage me={ME} />);
  const user = userEvent.setup({ delay: null });
  await screen.findByText("빠른거북");
  await changed(71);
  expect(await screen.findByText("토요일도 되나요")).toBeTruthy();
  expect(screen.getAllByRole("rowheader").map((each) => each.textContent)).toEqual([expect.stringContaining("빠른거북"), expect.stringContaining("느린고래")]);
  expect([staffConversations.mock.calls.length, staffConversation.mock.calls]).toEqual([1, [[{ path: { conversation_id: id(71) } }]]]);

  await user.type(screen.getByRole("searchbox"), "거북{Enter}");
  await waitFor(() => expect(staffConversations).toHaveBeenCalledTimes(2));
  await changed(71);
  await waitFor(() => expect(staffConversations).toHaveBeenCalledTimes(3));
  expect(staffConversation).toHaveBeenCalledTimes(1);
});
