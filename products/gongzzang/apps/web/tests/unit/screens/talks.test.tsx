/** 연락: 대화 목록, 대화 하나에서 쓰고 닫고 막기, 그리고 매물에 처음 보내는 글. */

import type { Conversation, ConversationMessages } from "@perfectory/platform/member";
import { Toasts } from "@perfectory/ui";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SignedInProvider } from "@/lib/session/signed-in";
import { Contact } from "@/screens/talks/contact";
import { NewTalk } from "@/screens/talks/new-talk";
import { Talk } from "@/screens/talks/talk";
import { Write } from "@/screens/talks/write";
import { membership } from "../../selling";
import { answerPlatform, press, refusal, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn() }));
let search = "";
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  usePathname: () => "/me/contact",
  useParams: () => ({}),
  useSelectedLayoutSegments: () => [],
  useSearchParams: () => new URLSearchParams(search),
}));
// 시험의 브라우저는 그림을 열지 못해요.
vi.mock("@/lib/data/talk-photos", async (actual) => ({
  ...(await actual<typeof import("@/lib/data/talk-photos")>()),
  readyPhoto: async (file: File) => {
    if (!file.type.startsWith("image/")) throw new Error("그림이 아니에요");
    return { file, src: `blob:${file.name}`, large: `blob:${file.name}`, width: 4, height: 3 };
  },
}));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
}));

const T = words.talks;
const talkOf = (changes: Partial<Conversation> = {}): Conversation => ({
  conversation_id: "c1",
  for_a_buyer: false,
  last_message: {
    mine: false,
    photos: 0,
    unsent: false,
    visit: null,
    listing: false,
    sent_at: "2026-12-24T01:00:00Z",
    text: "합성: 아직 있어요",
  },
  listing: {
    listing_id: "one",
    address: "가람시 다다동 12-3",
    category: "factory",
    photo: null,
    published: true,
  },
  mine_to_open: false,
  other: { kind: "brokerage", name: "합성 중개", changed_at: null, changed_to: null },
  visit: null,
  read_only: false,
  request: null,
  state: "open",
  unread: 2,
  ...changes,
});
const said = (number: number, text: string, mine = false, author: object | null = null) =>
  ({
    number,
    text,
    mine,
    by_me: mine,
    author,
    photos: [],
    unsent: false,
    visit: null,
    listing: null,
    reply_to: null,
    sent_at: `2026-12-24T0${number}:00:00Z`,
  }) as never;

let talk: Conversation;
let page: ConversationMessages;
let talks: Conversation[];
let memberships: unknown[];
let write: (text: string) => Response;
let sent: ReturnType<typeof answerPlatform>;

beforeEach(() => {
  vi.clearAllMocks();
  search = "";
  talk = talkOf();
  talks = [talk];
  memberships = [];
  page = {
    messages: [said(1, "합성: 안녕하세요", true), said(2, "합성: 아직 있어요")],
    mine_to_open: false,
    more: false,
    other_read: 1,
    unsent: [],
    visits: [],
    read_only: false,
    state: "open",
  };
  write = (text) => Response.json(said(3, text, true));
  sent = answerPlatform((call, body) => {
    if (call === "GET /me/memberships") return Response.json(memberships);
    if (call.startsWith("GET /me/conversations?") || call === "GET /me/conversations") {
      return Response.json({ items: talks, next_page_token: null });
    }
    if (call === "GET /me/conversations/c1") return Response.json(talk);
    if (call.startsWith("GET /me/conversations/c1/messages")) return Response.json(page);
    if (call === "POST /me/conversations/c1/messages") {
      return write((body as { text: string }).text);
    }
    if (call === "GET /listings/one") {
      return Response.json({
        listing: {
          listing_id: "one",
          category: "factory",
          deal_type: "sale",
          transaction_method: "direct",
          sale_price_krw: 480_000_000,
          parcels: [],
          spaces: [],
        },
        address: "가람시 다다동 12-3",
        organization_id: null,
      });
    }
    if (call === "POST /me/conversations") return Response.json({ conversation_id: "made" });
    return undefined;
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const open = () =>
  show(
    <>
      <Talk id="c1" />
      <Toasts />
    </>,
  );
const field = () => screen.findByRole("textbox", { name: T.talk.write });
const writes = async (text: string) => {
  const box = await field();
  fireEvent.change(box, { target: { value: text } });
  press("보내기");
};

describe("목록", () => {
  it("상대와 매물과 마지막 글을 말하고, 안 읽은 수를 보여요", async () => {
    show(<Contact>{null}</Contact>);
    const card = await screen.findByRole("button", { name: "합성 중개, 합성: 아직 있어요" });
    expect(screen.getByText(/중개사무소 · .*공장/)).toBeTruthy();
    expect(screen.getByText("2")).toBeTruthy();
    fireEvent.click(card);
    expect(router.push).toHaveBeenLastCalledWith("/me/contact/c1");
  });

  it("읽기만 하는 분의 목록에는 안 읽은 수가 없어요", async () => {
    talks = [talkOf({ read_only: true })];
    memberships = [membership("brokerage", { role: "assistant" })];
    show(<Contact>{null}</Contact>);
    await screen.findByRole("button", { name: "합성 중개, 합성: 아직 있어요" });
    expect(screen.queryByText("2")).toBeNull();
    expect(await screen.findByText(T.talk.shut.readOnly)).toBeTruthy();
    expect(screen.queryByText(T.together)).toBeNull();
  });

  it("중개사무소는 내 의뢰 대신 함께 읽는다는 말을 봐요", async () => {
    memberships = [membership("brokerage")];
    show(<Contact>{null}</Contact>);
    expect(await screen.findByText(T.together)).toBeTruthy();
    expect(screen.queryByRole("radio", { name: T.tab.deal })).toBeNull();
  });
});

describe("대화", () => {
  it("쓰면 그대로 보내고, 읽은 것을 알려요", async () => {
    open();
    expect(await screen.findByText("합성: 아직 있어요")).toBeTruthy();
    await writes("합성: 내일 볼 수 있나요?");
    await waitFor(() =>
      expect(sent("POST /me/conversations/c1/messages")).toEqual([
        { text: "합성: 내일 볼 수 있나요?" },
      ]),
    );
    expect(sent("POST /me/conversations/c1/read").length).toBeGreaterThan(0);
    expect(((await field()) as HTMLTextAreaElement).value).toBe("");
  });

  it("못 보낸 글은 이유와 함께 남아요", async () => {
    write = () => refusal(409, "conversation_paused");
    open();
    await screen.findByText("합성: 아직 있어요");
    await writes("합성: 계신가요?");
    expect(await screen.findByText("합성: 계신가요?")).toBeTruthy();
    expect(await screen.findByText(new RegExp(T.talk.notSent.conversation_paused))).toBeTruthy();
  });

  it("상대가 닫은 대화에는 쓸 수 없고, 여는 단추도 없어요", async () => {
    talk = talkOf({ state: "closed" });
    page = { ...page, state: "closed" };
    open();
    expect(await screen.findByText(T.talk.shut.closedByOther)).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: T.talk.act.reopen })).toBeNull();
  });

  it("중개보조원은 읽기만 하고, 쓰는 칸도 메뉴도 없이 누가 답하는지 봐요", async () => {
    talk = talkOf({ read_only: true });
    page = { ...page, read_only: true };
    open();
    expect(await screen.findByText("합성: 아직 있어요")).toBeTruthy();
    expect(screen.getByText(T.talk.shut.readOnly)).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: T.talk.more })).toBeNull();
  });

  it("내가 닫은 대화는 다시 열어요", async () => {
    talk = talkOf({ state: "closed", mine_to_open: true });
    page = { ...page, state: "closed", mine_to_open: true };
    open();
    fireEvent.click(await screen.findByRole("button", { name: T.talk.act.reopen }));
    await waitFor(() => expect(sent("POST /me/conversations/c1/reopen")).toHaveLength(1));
  });

  it("중개법인의 연락은 무엇이 막히는지 말하고 나서 막아요", async () => {
    talk = talkOf({ for_a_buyer: true });
    open();
    expect(await screen.findByText(T.talk.forBuyer)).toBeTruthy();
    press(T.talk.more);
    fireEvent.click(await screen.findByRole("menuitem", { name: T.talk.act.blockBrokerage }));
    const ask = await screen.findByRole("dialog", { name: T.talk.stopAsk.title });
    expect(sent("POST /me/conversations/c1/block")).toEqual([]);
    fireEvent.click(within(ask).getByRole("button", { name: T.talk.stopAsk.stop }));
    await waitFor(() => expect(sent("POST /me/conversations/c1/block")).toHaveLength(1));
  });

  it.each([
    [null, "담당하는 분이 바뀌었어요"],
    [
      { name: "합성이", division: "소속공인중개사" },
      "담당하는 분이 합성이 소속공인중개사로 바뀌었어요",
    ],
    [{ name: "합성이", division: "중개보조원" }, "담당하는 분이 합성이 중개보조원으로 바뀌었어요"],
    [{ name: "합성이", division: null }, "담당하는 분이 합성이 님으로 바뀌었어요"],
  ])("담당이 바뀐 자리를 그 뒤의 첫 글 위에 적어요: %o", async (changed_to, words) => {
    talk = talkOf({
      other: {
        kind: "brokerage",
        name: "합성 중개",
        changed_at: "2026-12-24T01:30:00Z",
        changed_to,
      },
    });
    open();
    expect(await screen.findByText(new RegExp(words))).toBeTruthy();
    expect(screen.queryByText(T.talk.changedNote)).toBeNull();
  });
});

describe("글 하나에 할 일", () => {
  const A = T.acts;
  const acts = async (at: number, name: string) => {
    const buttons = await screen.findAllByRole("button", { name: "이 글에서 할 일" });
    fireEvent.click(buttons.at(at) as Element);
    fireEvent.click(await screen.findByRole("menuitem", { name }));
  };
  const report = async () => {
    open();
    await screen.findByText("합성: 아직 있어요");
    await acts(-1, A.report.do);
    return within(await screen.findByRole("dialog", { name: A.report.title }));
  };

  it("이유를 안 고르고 누르면 고르라고 하고, 고르면 신고한 뒤 차단할 수 있어요", async () => {
    const ask = await report();
    fireEvent.click(ask.getByRole("button", { name: A.report.do }));
    expect(await ask.findByText(A.report.pick)).toBeTruthy();
    expect(sent("POST /me/conversations/c1/messages/2/report")).toEqual([]);
    fireEvent.click(ask.getByRole("radio", { name: new RegExp(A.report.reason.fraud) }));
    expect(ask.queryByRole("textbox")).toBeNull();
    fireEvent.click(ask.getByRole("button", { name: A.report.do }));
    const done = within(await screen.findByRole("dialog", { name: A.report.done }));
    expect(sent("POST /me/conversations/c1/messages/2/report")).toEqual([
      { reason: "fraud", memo: null },
    ]);
    expect(sent("POST /me/conversations/c1/block")).toEqual([]);
    fireEvent.click(done.getByRole("button", { name: T.talk.act.blockThem }));
    await waitFor(() => expect(sent("POST /me/conversations/c1/block")).toHaveLength(1));
  });

  it("다른 문제는 적어서 보내고, 의뢰의 대화에서는 차단하라고 하지 않아요", async () => {
    talk = talkOf({ listing: null });
    const ask = await report();
    fireEvent.click(ask.getByRole("radio", { name: A.report.reason.other }));
    fireEvent.change(ask.getByRole("textbox"), { target: { value: " 합성: 자꾸 전화해요 " } });
    fireEvent.click(ask.getByRole("button", { name: A.report.do }));
    const done = within(await screen.findByRole("dialog", { name: A.report.done }));
    expect(sent("POST /me/conversations/c1/messages/2/report")).toEqual([
      { reason: "other", memo: "합성: 자꾸 전화해요" },
    ]);
    expect(done.queryByRole("button", { name: T.talk.act.blockThem })).toBeNull();
  });

  it("내가 하루 안에 쓴 글만 지우고, 지우면 지웠다는 말만 남아요", async () => {
    const now = new Date().toISOString();
    page.messages = [
      { ...(said(1, "합성: 어제 글", true) as object), sent_at: "2026-12-01T00:00:00Z" },
      { ...(said(2, "합성: 동료의 글", true) as object), by_me: false, sent_at: now },
      { ...(said(3, "합성: 잘못 쓴 글", true) as object), sent_at: now },
    ] as never;
    open();
    await screen.findByText("합성: 잘못 쓴 글");
    expect(screen.getAllByRole("button", { name: "이 글에서 할 일" })).toHaveLength(1);
    await acts(0, A.unsay.do);
    const ask = within(await screen.findByRole("dialog", { name: A.unsay.title }));
    page = { ...page, messages: [], unsent: [3] };
    fireEvent.click(ask.getByRole("button", { name: A.unsay.do }));
    await waitFor(() => expect(sent("DELETE /me/conversations/c1/messages/3")).toHaveLength(1));
    await waitFor(() => expect(screen.queryByText("합성: 잘못 쓴 글")).toBeNull());
    expect(screen.getByText("합성: 동료의 글")).toBeTruthy();
  });
});

describe("사진", () => {
  it("신고를 다루는 화면이 나오기 전에는 고를 수 없어요", async () => {
    open();
    await field();
    expect(screen.queryByRole("button", { name: "사진 고르기" })).toBeNull();
  });

  it("준비가 끝나기 전에 보내도 글과 사진이 함께 가고, 못 여는 파일은 빠져요", async () => {
    const onSay = vi.fn();
    show(
      <>
        <Write onSay={onSay} photos />
        <Toasts />
      </>,
    );
    const files = [
      new File(["a"], "하나.jpg", { type: "image/jpeg" }),
      new File(["b"], "둘.txt", { type: "text/plain" }),
    ];
    fireEvent.change(document.querySelector("input[type=file]") as Element, { target: { files } });
    await writes("합성: 사진이에요");
    await waitFor(() => expect(onSay).toHaveBeenCalledTimes(1));
    expect(onSay).toHaveBeenCalledWith("합성: 사진이에요", [
      expect.objectContaining({ src: "blob:하나.jpg" }),
    ]);
    expect(await screen.findByText("둘.txt 파일은 사진으로 열리지 않아요")).toBeTruthy();
    expect(screen.queryByRole("list", { name: "고른 사진" })).toBeNull();
  });

  it("받은 사진은 작은 그림으로 보이고, 목록은 몇 장인지 말해요", async () => {
    page.messages = [
      {
        ...(said(1, "") as object),
        photos: [{ photo_id: "p1", width: 4, height: 3 }],
      } as never,
    ];
    open();
    const photo = await screen.findByRole("button", { name: "사진 크게 보기" });
    expect(photo.querySelector("img")?.getAttribute("src")).toBe(
      "/api/platform/v1/me/conversations/c1/photos/p1?size=small",
    );
    cleanup();
    talks = [
      talkOf({ last_message: { ...(talk.last_message as object), text: "", photos: 2 } as never }),
    ];
    show(<Contact>{null}</Contact>);
    expect(await screen.findByRole("button", { name: "합성 중개, 사진 2장" })).toBeTruthy();
  });
});

describe("처음 보내는 글", () => {
  const begin = () => {
    search = "listing=one";
    show(
      <SignedInProvider signedIn>
        <NewTalk />
      </SignedInProvider>,
    );
  };

  it("인사를 적어 두고, 보내면 그 대화로 가요", async () => {
    talks = [];
    begin();
    expect(((await field()) as HTMLTextAreaElement).value).toBe(T.talk.hello);
    press("보내기");
    await waitFor(() =>
      expect(sent("POST /me/conversations")).toEqual([{ listing_id: "one", text: T.talk.hello }]),
    );
    await waitFor(() => expect(router.replace).toHaveBeenLastCalledWith("/me/contact/made"));
  });

  it("나누던 대화가 있으면 새로 시작하지 않고 그리로 가요", async () => {
    begin();
    await waitFor(() => expect(router.replace).toHaveBeenLastCalledWith("/me/contact/c1"));
    expect(sent("POST /me/conversations")).toEqual([]);
  });
});
