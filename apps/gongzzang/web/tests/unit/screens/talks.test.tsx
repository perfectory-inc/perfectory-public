/** 연락: 대화 목록, 대화 하나에서 쓰고 닫고 막기, 그리고 매물에 처음 보내는 글. */

import { koreaToday } from "@perfectory/korean";
import type { Conversation, ConversationMessages } from "@perfectory/platform/member";
import { Toasts } from "@perfectory/ui";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { forgetWritten } from "@/lib/auth/log-out";
import { env } from "@/lib/public-env";
import { SignedInProvider } from "@/lib/session/signed-in";
import { Contact } from "@/screens/talks/contact";
import { NewTalk } from "@/screens/talks/new-talk";
import { Talk } from "@/screens/talks/talk";
import { Write } from "@/screens/talks/write";
import { membership } from "../../selling";
import { answerPlatform, press, refusal, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn() }));
let search = "";
let segments: string[] = [];
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  usePathname: () => "/me/contact",
  useParams: () => ({}),
  useSelectedLayoutSegments: () => segments,
  useSearchParams: () => new URLSearchParams(search),
}));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
}));

/** 신호를 보내는 서버 대신. */
class News {
  static opened: News[] = [];
  private out?: ReadableStreamDefaultController<Uint8Array>;
  readonly answer = new Response(
    new ReadableStream<Uint8Array>({
      start: (out) => {
        this.out = out;
      },
    }),
  );
  constructor(
    readonly url: string,
    readonly asked: RequestInit,
  ) {
    News.opened.push(this);
    asked.signal?.addEventListener("abort", () => this.breaks());
  }
  breaks = () => this.out?.error(new TypeError("network error"));
  tell = (type: string, data: object = {}) =>
    act(async () => {
      const event = `event: ${type}\ndata: ${JSON.stringify(data)}\n\n`;
      this.out?.enqueue(new TextEncoder().encode(event));
      // 읽는 쪽이 받아서 화면을 고칠 틈이에요.
      for (let turn = 0; turn < 9; turn++) await Promise.resolve();
    });
}

const STREAM = `${env.NEXT_PUBLIC_PLATFORM_API_BASE_URL}/v1/stream`;
/** 처음 여는 신호. 가진 것이 30초까지 묵었을 수 있어서, 그때부터 바뀐 것을 듣고 싶다고 말해요. */
const OPENED = new RegExp(`^${STREAM}\\?read_ms_ago=3\\d{4}$`);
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
    idempotency_key: null,
    author,
    photos: [],
    unsent: false,
    unsend_until: null,
    visit: null,
    listing: null,
    reply_to: null,
    sent_at: `2026-12-24T0${number}:00:00Z`,
  }) as never;

let talk: Conversation;
let page: ConversationMessages;
let talks: Conversation[];
let memberships: unknown[];
let write: (text: string) => Response | Promise<Response>;
let visit: () => Response;
let visibility: string;
let replies: string[];
let found: object[];
let phone: string | null;
let own: object[];
let older: object[];
let sent: ReturnType<typeof answerPlatform>;
/** 지금까지 물은 수. */
let asked: number;

const listing = () =>
  visibility === "private"
    ? refusal(404, "no_such_listing")
    : Response.json({
        listing: {
          listing_id: "one",
          category: "factory",
          deal_type: "sale",
          transaction_method: "direct",
          sale_price_krw: 480_000_000,
          visibility,
          parcels: [],
          spaces: [],
        },
        address: "가람시 다다동 12-3",
        organization_id: null,
      });

beforeEach(() => {
  vi.clearAllMocks();
  News.opened = [];
  asked = 0;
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
  visit = () => Response.json(talk);
  visibility = "public";
  replies = [];
  found = [];
  phone = "01000000000";
  own = [];
  older = [];
  // 앞에서부터 처음 맞는 것이 답해요.
  const answers: [RegExp, (body: never, call: string) => Response | Promise<Response>][] = [
    [/^GET \/me$/, () => Response.json({ contact: { phone } })],
    [/^GET \/me\/memberships$/, () => Response.json(memberships)],
    [/^GET \/listings\?/, () => Response.json({ items: own, next_page_token: null })],
    [/^GET \/me\/saved-replies$/, () => Response.json({ texts: replies })],
    [
      /^PUT \/me\/saved-replies$/,
      ({ texts }: { texts: string[] }) => {
        replies = texts;
        return Response.json({ texts });
      },
    ],
    [/^GET \/listings\/one$/, listing],
    [
      /^GET \/me\/conversations(\?|$)/,
      () => Response.json({ items: talks, next_page_token: null }),
    ],
    [/^GET \/me\/conversations\/c1$/, () => Response.json(talk)],
    [/^GET .*\/messages\/search/, () => Response.json({ messages: found, more: false })],
    [
      /^GET .*\/messages\?.*before=/,
      () => Response.json({ ...page, more: false, messages: older }),
    ],
    [/^GET .*\/messages/, () => Response.json(page)],
    [/^POST .*\/messages$/, ({ text }: { text: string }) => write(text)],
    [/^POST .*\/visits/, () => visit()],
    [/^POST \/me\/conversations$/, () => Response.json({ conversation_id: "made" })],
    [/^POST .*\/typing$/, () => new Response(null, { status: 204 })],
    [/^POST \/me\/stream-passes$/, () => Response.json({ pass: "one-use" })],
  ];
  sent = answerPlatform((call, body) =>
    answers.find(([asked]) => asked.test(call))?.[1](body as never, call),
  );
  const platform = fetch;
  vi.stubGlobal("fetch", async (address: string, init: RequestInit) => {
    asked += 1;
    return String(address).startsWith(STREAM)
      ? new News(address, init).answer
      : platform(address, init);
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const open = () =>
  show(
    <SignedInProvider signedIn>
      <Talk id="c1" />
      <Toasts />
    </SignedInProvider>,
  );
const field = () => screen.findByRole("textbox", { name: T.talk.write });
/** 치는 동안에는 안 찾고, Enter 를 치면 찾아요. */
const seek = async (label: string, q: string) => {
  const box = await screen.findByRole("searchbox", { name: label });
  fireEvent.change(box, { target: { value: q } });
  fireEvent.keyDown(box, { key: "Enter" });
  fireEvent.keyUp(box, { key: "Enter" });
};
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

  it("치면 상대에게 알리고, 되살린 글과 보낸 뒤의 빈 칸에는 알리지 않아요", async () => {
    const TYPING = "POST /me/conversations/c1/typing";
    sessionStorage.setItem("gongzzang:talk:c1", "합성: 적던 글");
    open();
    await waitFor(async () =>
      expect(((await field()) as HTMLTextAreaElement).value).toBe("합성: 적던 글"),
    );
    expect(sent(TYPING)).toHaveLength(0);
    await writes("합성: 내일 볼 수 있나요?");
    await waitFor(() => expect(sent("POST /me/conversations/c1/messages")).toHaveLength(1));
    expect(sent(TYPING)).toHaveLength(1);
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
    press(T.talk.more);
    expect((await screen.findAllByRole("menuitem")).map((item) => item.textContent)).toEqual([
      T.talk.find,
    ]);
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

describe("신호", () => {
  const SAID = "GET /me/conversations/c1/messages?after=2";
  const LIST = "GET /me/conversations";
  const hear = async () => {
    show(
      <SignedInProvider signedIn>
        <Contact>
          <Talk id="c1" />
        </Contact>
      </SignedInProvider>,
    );
    await screen.findByRole("button", { name: "합성 중개, 합성: 아직 있어요" });
    await field();
    // 읽었다고 알린 뒤의 다시 읽기까지 끝나요.
    await waitFor(() => expect(sent(LIST)).toHaveLength(2));
    // 입장표는 머리말로만 가요. 주소는 기록에 남아요.
    expect(News.opened.map(({ url, asked }) => [url, asked.headers])).toEqual([
      [expect.stringMatching(OPENED), { authorization: "Bearer one-use" }],
    ]);
    return News.opened[0] as News;
  };
  beforeEach(() => {
    segments = ["c1"];
  });
  afterEach(() => {
    segments = [];
    vi.useRealTimers();
  });

  it("신호를 처음 이어도 방금 읽은 것을 다시 묻지 않아요", async () => {
    const news = await hear();
    const before = asked;
    await news.tell("still");
    await news.tell("conversation", changed([said(2, "합성: 아직 있어요")], 0));
    expect(asked).toBe(before);
  });

  it("로그아웃하면 신호를 바로 닫아요", async () => {
    const news = await hear();
    forgetWritten();
    expect(news.asked.signal?.aborted).toBe(true);
  });

  it("바뀐 대화의 신호가 오면 목록과 그 대화만 바로 다시 읽어요", async () => {
    const news = await hear();
    page = { ...page, messages: [said(3, "합성: 방금 온 글")] };
    await news.tell("conversation", { conversation_id: "other" });
    await waitFor(() => expect(sent(LIST)).toHaveLength(3));
    expect(sent(SAID)).toHaveLength(0);
    await news.tell("conversation", { conversation_id: "c1" });
    expect(await screen.findByText("합성: 방금 온 글")).toBeTruthy();
    expect(sent(SAID)).toHaveLength(1);
  });

  /** `c1` 이 이렇게 바뀌었다는 신호의 자료. */
  const changed = (messages: object[], unread: number, changes: object = {}) => {
    const { text, sent_at } = messages.at(-1) as { text: string; sent_at: string };
    return {
      conversation_id: "c1",
      now: {
        conversation: talkOf({
          unread,
          last_message: { ...(talkOf().last_message as object), text, sent_at } as never,
        }),
        messages: { ...page, more: true, messages, ...changes },
        unread: { count: unread, contacts: unread, deal_leads: 0 },
      },
    };
  };
  const READ = "POST /me/conversations/c1/read";

  it("신호에 실려 온 글은 다시 읽지 않고 바로 보이고, 읽었다고만 알려요", async () => {
    const news = await hear();
    await news.tell("still");
    await news.tell(
      "conversation",
      changed([said(2, "합성: 아직 있어요"), said(3, "합성: 방금 온 글")], 1),
    );
    // 목록과 대화에 하나씩이에요.
    await waitFor(() => expect(screen.getAllByText("합성: 방금 온 글")).toHaveLength(2));
    await waitFor(() => expect(sent(READ).at(-1)).toEqual({ number: 3 }));
    await news.tell("conversation", changed([said(3, "", false)], 0, { unsent: [3] }));
    await waitFor(() => expect(screen.queryByText("합성: 방금 온 글")).toBeNull());
    expect([sent(LIST).length, sent(SAID).length, sent(READ).length]).toEqual([2, 0, 2]);
  });

  it("상대가 치고 있으면 보이고, 새 글이 오거나 대화가 닫히면 바로 사라져요", async () => {
    const news = await hear();
    const typing = () => screen.queryByText("합성 중개 입력 중");
    await news.tell("typing", { conversation_id: "other" });
    expect(typing()).toBeNull();
    await news.tell("typing", { conversation_id: "c1" });
    expect(typing()).toBeTruthy();
    await news.tell("conversation", changed([said(3, "합성: 방금 온 글")], 1));
    await waitFor(() => expect(screen.getAllByText("합성: 방금 온 글")).toHaveLength(2));
    expect(typing()).toBeNull();
    await news.tell("typing", { conversation_id: "c1" });
    expect(typing()).toBeTruthy();
    const closed = changed([said(3, "합성: 방금 온 글")], 0, { state: "closed" });
    await news.tell("conversation", closed);
    await waitFor(() => expect(typing()).toBeNull());
    // 다시 읽지 않아요.
    expect([sent(LIST).length, sent(SAID).length]).toEqual([2, 0]);
  });

  it("실려 온 글과 가진 글 사이가 비면 그 사이를 읽어요", async () => {
    const news = await hear();
    page = { ...page, messages: [said(3, "합성: 빠진 글"), said(4, "합성: 새 글")] };
    await news.tell("conversation", changed([said(4, "합성: 새 글")], 2));
    expect(await screen.findByText("합성: 빠진 글")).toBeTruthy();
    expect([sent(LIST).length, sent(SAID).length]).toEqual([2, 1]);
  });

  it("내 글의 신호가 답보다 먼저 와도 글은 하나예요", async () => {
    let answer = (_: Response) => {};
    write = () =>
      new Promise<Response>((done) => {
        answer = done;
      });
    const news = await hear();
    await news.tell("still");
    const key = "00000000-0000-4000-8000-000000000001";
    vi.spyOn(crypto, "randomUUID").mockReturnValueOnce(key);
    await writes("합성: 내가 쓴 글");
    const mine = { ...(said(3, "합성: 내가 쓴 글", true) as object), idempotency_key: key };
    await waitFor(() => expect(sent("POST /me/conversations/c1/messages")).toHaveLength(1));
    await news.tell("conversation", changed([mine], 0));
    await waitFor(() => expect(screen.getAllByText(/내가 쓴 글/)).toHaveLength(2));
    await act(async () => answer(Response.json(mine)));
    expect(screen.getAllByText(/내가 쓴 글/)).toHaveLength(2);
    expect([sent(LIST).length, sent(SAID).length, sent(READ).length]).toEqual([2, 0, 1]);
  });

  it("듣는 동안에는 몇 초마다 묻지 않고, 못 듣게 되면 다시 그렇게 물어요", async () => {
    const news = await hear();
    vi.useFakeTimers();
    const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
    await news.tell("again");
    await pass(0);
    expect(sent(SAID)).toHaveLength(1);
    await pass(20_000);
    expect(sent(SAID)).toHaveLength(1);
    // 끊긴 화면은 곧 다시 이어지니, 그동안은 묻지 않아요.
    news.breaks();
    await pass(19_000);
    expect(sent(SAID)).toHaveLength(1);
    await pass(1_000);
    await pass(20_000);
    expect(sent(SAID).length).toBeGreaterThan(3);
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
    const until = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString();
    page.messages = [
      { ...(said(1, "합성: 어제 글", true) as object), unsend_until: until(-1) },
      { ...(said(2, "합성: 동료의 글", true) as object), by_me: false },
      { ...(said(3, "합성: 잘못 쓴 글", true) as object), unsend_until: until(1) },
    ] as never;
    open();
    await screen.findByText("합성: 잘못 쓴 글");
    for (const button of screen.getAllByRole("button", { name: "이 글에서 할 일" }).slice(0, 2)) {
      fireEvent.click(button);
      await screen.findByRole("menuitem", { name: T.reply });
      expect(screen.queryByRole("menuitem", { name: A.unsay.do })).toBeNull();
      fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    }
    await acts(-1, A.unsay.do);
    const ask = within(await screen.findByRole("dialog", { name: A.unsay.title }));
    page = { ...page, messages: [], unsent: [3] };
    fireEvent.click(ask.getByRole("button", { name: A.unsay.do }));
    await waitFor(() => expect(sent("DELETE /me/conversations/c1/messages/3")).toHaveLength(1));
    await waitFor(() => expect(screen.queryByText("합성: 잘못 쓴 글")).toBeNull());
    expect(screen.getByText("합성: 동료의 글")).toBeTruthy();
  });
});

describe("방문 약속", () => {
  const V = T.visit;
  const AT = "2099-12-29T01:00:00Z";
  const WHEN = "2099년 12월 29일 화요일 오전 10:00";
  const visited = (number: number, step: string, mine: boolean, of = number, at = AT) =>
    ({
      ...(said(number, step === "proposed" ? "합성: 정문" : "", mine) as object),
      visit: { number: of, step, starts_at: at },
    }) as never;
  const ask = async () => {
    open();
    await field();
    press("더 보내기");
    fireEvent.click(await screen.findByRole("menuitem", { name: V.title }));
    return within(await screen.findByRole("dialog", { name: V.ask.title }));
  };
  const placeOf = (dialog: ReturnType<typeof within>) =>
    dialog.getByRole("textbox", { name: V.ask.place }) as HTMLInputElement;

  it("내일이 골라져 있고, 날을 지우고 누르면 그 칸으로 가서 고르라고 해요", async () => {
    const dialog = await ask();
    await waitFor(() => expect(placeOf(dialog).value).toBe("가람시 다다동 12-3"));
    expect(dialog.queryByText(V.ask.placeHelp)).toBeNull();
    const parts = () => dialog.getAllByRole("spinbutton");
    const tomorrow = koreaToday(new Date(Date.now() + 24 * 60 * 60_000));
    // 시험의 말은 영어라 차례가 달라요.
    expect(new Set(parts().map((part) => Number(part.getAttribute("aria-valuenow"))))).toEqual(
      new Set(tomorrow.split("-").map(Number)),
    );
    for (const part of parts()) {
      act(() => part.focus());
      for (const _ of "2026") fireEvent.keyDown(part, { key: "Backspace" });
    }
    act(() => placeOf(dialog).focus());
    fireEvent.click(dialog.getByRole("button", { name: V.ask.do }));
    expect(await dialog.findByText(V.ask.dayLack)).toBeTruthy();
    await waitFor(() => expect(parts()).toContain(document.activeElement));
    expect(sent("POST /me/conversations/c1/visits")).toEqual([]);
  });

  it.each([
    ["볼 수 없게 된 매물이면 사려는 분에게", "private", {}],
    [
      "올린 분에게만 보이는 매물이면 올린 분에게도",
      "verified_business",
      { other: { kind: "member", name: "합성 손님", changed_at: null, changed_to: null } },
    ],
  ] as const)("%s 주소를 적어 주지 않아요", async (_, seen, changes) => {
    visibility = seen;
    talk = talkOf(changes);
    const dialog = await ask();
    await waitFor(() => expect(sent("GET /listings/one").length).toBeGreaterThan(0));
    expect(dialog.getByText(V.ask.placeHelp)).toBeTruthy();
    expect(placeOf(dialog).value).toBe("");
  });

  it("상대의 제안에 좋다고 하고, 다른 때로 다시 제안하고, 거절해요", async () => {
    page.messages = [visited(1, "proposed", false)];
    page.visits = [{ number: 1, state: "proposed", starts_at: AT }];
    open();
    expect(await screen.findByText(WHEN)).toBeTruthy();
    expect(screen.getByText("합성: 정문")).toBeTruthy();
    press(V.agree);
    await waitFor(() => expect(sent("POST /me/conversations/c1/visits/1/agree")).toHaveLength(1));
    press(V.another);
    const dialog = within(await screen.findByRole("dialog", { name: V.ask.title }));
    expect(placeOf(dialog).value).toBe("합성: 정문");
  });

  it("다른 때로 보내면 고른 때가 서울의 시각으로 가요", async () => {
    const at = new Date(Date.now() + 40 * 24 * 60 * 60_000);
    at.setUTCHours(1, 0, 0, 0);
    page.messages = [visited(1, "proposed", false, 1, at.toISOString())];
    page.visits = [{ number: 1, state: "proposed", starts_at: at.toISOString() }];
    open();
    await screen.findByText("합성: 정문");
    press(V.another);
    const dialog = within(await screen.findByRole("dialog", { name: V.ask.title }));
    visit = () => refusal(409, "conversation_paused");
    fireEvent.click(dialog.getByRole("button", { name: V.ask.do }));
    expect(await dialog.findByText(V.refused.conversation_paused)).toBeTruthy();
    visit = () => Response.json({});
    fireEvent.click(dialog.getByRole("button", { name: V.ask.do }));
    const asked = { starts_at: at.toISOString(), place: "합성: 정문" };
    await waitFor(() => expect(sent("POST /me/conversations/c1/visits")).toEqual([asked, asked]));
    await waitFor(() =>
      expect(document.querySelector(".panel-ask")?.hasAttribute("inert")).toBe(true),
    );
  });

  it("어려우면 거절하고, 이미 바뀐 약속이면 그렇다고 말해요", async () => {
    page.messages = [visited(1, "proposed", false)];
    page.visits = [{ number: 1, state: "proposed", starts_at: AT }];
    visit = () => refusal(409, "visit_over");
    open();
    await screen.findByText(WHEN);
    press(V.refuse);
    expect(await screen.findByText(V.refused.visit_over)).toBeTruthy();
    expect(sent("POST /me/conversations/c1/visits/1/cancel")).toHaveLength(1);
  });

  it("정해진 약속은 대화 맨 위와 목록에 보이고, 물어보고 나서 취소해요", async () => {
    talk = talkOf({ visit: { number: 1, starts_at: AT, place: "합성: 후문" } });
    talks = [talk];
    page.messages = [visited(1, "proposed", true), visited(2, "agreed", false, 1)];
    page.visits = [{ number: 1, state: "agreed", starts_at: AT }];
    open();
    expect(await screen.findByText("합성: 후문")).toBeTruthy();
    expect(screen.getByText(V.state.agreed)).toBeTruthy();
    expect(screen.getByText(`좋아요. ${WHEN}에 만나요.`)).toBeTruthy();
    expect(screen.queryByText(V.waiting)).toBeNull();
    press(V.menu);
    fireEvent.click(await screen.findByRole("menuitem", { name: V.stop.do }));
    const stop = within(await screen.findByRole("dialog", { name: V.stop.title }));
    expect(sent("POST /me/conversations/c1/visits/1/cancel")).toEqual([]);
    fireEvent.click(stop.getByRole("button", { name: V.stop.do }));
    await waitFor(() => expect(sent("POST /me/conversations/c1/visits/1/cancel")).toHaveLength(1));
    cleanup();
    show(<Contact>{null}</Contact>);
    expect(await screen.findByText(`${WHEN}에 방문해요`)).toBeTruthy();
  });

  it("취소되거나 만날 때가 지난 약속은 대화 맨 위와 목록에서 사라져요", async () => {
    const soon = new Date(Date.now() + 1500).toISOString();
    talk = talkOf({ visit: { number: 1, starts_at: soon, place: "합성: 후문" } });
    talks = [talk];
    open();
    show(<Contact>{null}</Contact>);
    expect(await screen.findByText("합성: 후문")).toBeTruthy();
    expect(await screen.findByText(/에 방문해요$/)).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("합성: 후문")).toBeNull(), { timeout: 3000 });
    await waitFor(() => expect(screen.queryByText(/에 방문해요$/)).toBeNull());
    cleanup();

    talk = talkOf({ visit: { number: 1, starts_at: AT, place: "합성: 후문" } });
    page.visits = [{ number: 1, state: "agreed", starts_at: AT }];
    open();
    expect(await screen.findByText("합성: 후문")).toBeTruthy();
    press(V.menu);
    fireEvent.click(await screen.findByRole("menuitem", { name: V.stop.do }));
    const stop = within(await screen.findByRole("dialog", { name: V.stop.title }));
    talk = talkOf();
    fireEvent.click(stop.getByRole("button", { name: V.stop.do }));
    await waitFor(() => expect(screen.queryByText("합성: 후문")).toBeNull());
  });

  it("거절한 것과 정해진 뒤에 취소한 것을 다르게 말하고, 지난 제안에는 답할 수 없어요", async () => {
    const past = "2026-12-01T01:00:00Z";
    page.messages = [
      visited(1, "proposed", true),
      visited(2, "cancelled", false, 1),
      visited(3, "proposed", true),
      visited(4, "agreed", false, 3),
      visited(5, "cancelled", false, 3),
      visited(6, "proposed", false, 6, past),
    ];
    page.visits = [
      { number: 1, state: "cancelled", starts_at: AT },
      { number: 3, state: "cancelled", starts_at: AT },
      { number: 6, state: "proposed", starts_at: past },
    ];
    open();
    expect(await screen.findByText(`${WHEN}에는 만나기 어려워요.`)).toBeTruthy();
    expect(screen.getByText(`${WHEN} 약속을 취소했어요.`)).toBeTruthy();
    expect(screen.getByText(V.state.late)).toBeTruthy();
    expect(screen.queryByRole("button", { name: V.agree })).toBeNull();
  });

  it.each([
    ["우리 매물에 온 중개법인의 연락", { for_a_buyer: true }],
    ["맡긴 의뢰의 대화", { listing: null }],
  ])("중개법인에게도 만나자고 해요: %s", async (_, of) => {
    talk = talkOf(of);
    open();
    await field();
    press("더 보내기");
    fireEvent.click(await screen.findByRole("menuitem", { name: V.title }));
    expect(await screen.findByRole("dialog", { name: V.ask.title })).toBeTruthy();
  });

  it("읽기만 하는 분에게는 약속에 답하는 단추가 없어요", async () => {
    talk = talkOf({ read_only: true });
    page = { ...page, read_only: true, messages: [visited(1, "proposed", false)] };
    open();
    expect(await screen.findByText(WHEN)).toBeTruthy();
    expect(screen.queryByRole("button", { name: V.agree })).toBeNull();
  });
});

describe("글 말고 보내는 것", () => {
  const more = async (name: string) => {
    open();
    await field();
    press("더 보내기");
    fireEvent.click(await screen.findByRole("menuitem", { name }));
  };
  const messages = () => sent("POST /me/conversations/c1/messages");
  const buyer = { kind: "member", name: "합성 손님", changed_at: null, changed_to: null } as const;
  const listed = (listing_id: string, seen = "public", publication = "published") => ({
    listing: {
      listing_id,
      category: "warehouse",
      deal_type: "sale",
      sale_price_krw: 480_000_000,
      visibility: seen,
      photos: [],
    },
    address: `가람시 다다동 ${listing_id}`,
    state: { publication },
  });

  it("내 매물은 공개된 다른 매물만 고르고, 고르면 카드만 보내요", async () => {
    talk = talkOf({ other: buyer });
    own = [listed("one"), listed("2"), listed("3", "private"), listed("4", "public", "draft")];
    write = () =>
      Response.json({
        ...(said(3, "", true) as object),
        listing: {
          listing_id: "2",
          address: "가람시 다다동 2",
          category: "warehouse",
          photo: null,
          published: true,
        },
      });
    await more(T.offer.menu);
    const ask = within(await screen.findByRole("dialog", { name: T.offer.ask }));
    const picks = await ask.findAllByRole("button", { name: / 보내기$/ });
    expect(picks).toHaveLength(1);
    fireEvent.click(picks[0] as Element);
    await waitFor(() => expect(messages()).toEqual([{ text: "", listing_id: "2" }]));
    await waitFor(() => expect(screen.queryByText("보내는 중")).toBeNull());
    const seen = vi.spyOn(window.history, "pushState").mockImplementation(() => {});
    fireEvent.click(screen.getByRole("button", { name: "다다동 2 창고 매물 보기" }));
    expect(String(seen.mock.lastCall?.[2])).toContain("p=");
    seen.mockRestore();
  });

  it("지금 볼 수 없게 된 매물의 카드는 눌리지 않아요", async () => {
    page.messages = [
      {
        ...(said(1, "합성: 이 매물은 어때요?") as object),
        listing: {
          listing_id: "2",
          address: null,
          category: "land",
          photo: null,
          published: false,
        },
      } as never,
    ];
    open();
    expect(await screen.findByText(T.talk.notShown)).toBeTruthy();
    expect(screen.getAllByRole("button", { name: /매물 보기$/ })).toHaveLength(1);
  });

  it("매물을 올리지 않은 쪽과 의뢰의 대화에는 내 매물이 없어요", async () => {
    await more(T.phone.menu);
    press("더 보내기");
    await screen.findByRole("menuitem", { name: T.replies.title });
    expect(screen.queryByRole("menuitem", { name: T.offer.menu })).toBeNull();
  });

  it("전화번호는 보이는 번호를 확인하고 나서 보내요", async () => {
    await more(T.phone.menu);
    const ask = within(await screen.findByRole("dialog", { name: T.phone.ask }));
    expect(await ask.findByText("010-0000-0000")).toBeTruthy();
    expect(ask.getByText(/보낸 뒤 24시간 안에는/)).toBeTruthy();
    expect(messages()).toEqual([]);
    fireEvent.click(ask.getByRole("button", { name: T.phone.send }));
    await waitFor(() => expect(messages()).toEqual([{ text: "010-0000-0000" }]));
  });

  it("저장된 번호가 없으면 보낼 단추도 없어요", async () => {
    phone = null;
    await more(T.phone.menu);
    expect(await screen.findByText(T.phone.none)).toBeTruthy();
    expect(screen.queryByRole("button", { name: T.phone.send })).toBeNull();
  });

  it("자주 쓰는 말은 새로 적고 고치고 지우고, 누르면 적던 글 뒤에 붙어요", async () => {
    replies = ["합성: 네, 있어요"];
    await more(T.replies.title);
    fireEvent.click(await screen.findByRole("button", { name: T.replies.add }));
    const add = within(await screen.findByRole("dialog", { name: T.replies.add }));
    fireEvent.change(add.getByRole("textbox"), { target: { value: " 합성: 오후에 돼요 " } });
    fireEvent.click(add.getByRole("button", { name: T.replies.save }));
    await screen.findByRole("button", { name: "합성: 오후에 돼요" });
    const puts = () => sent("PUT /me/saved-replies").at(-1);
    expect(puts()).toEqual({ texts: ["합성: 네, 있어요", "합성: 오후에 돼요"] });

    fireEvent.click(screen.getAllByRole("button", { name: T.replies.menu })[0] as Element);
    fireEvent.click(await screen.findByRole("menuitem", { name: T.replies.edit }));
    const edit = within(await screen.findByRole("dialog", { name: T.replies.change }));
    expect((edit.getByRole("textbox") as HTMLTextAreaElement).value).toBe("합성: 네, 있어요");
    fireEvent.change(edit.getByRole("textbox"), { target: { value: "합성: 네" } });
    fireEvent.click(edit.getByRole("button", { name: T.replies.save }));
    await screen.findByRole("button", { name: "합성: 네" });
    expect(puts()).toEqual({ texts: ["합성: 네", "합성: 오후에 돼요"] });

    fireEvent.click(screen.getAllByRole("button", { name: T.replies.menu })[0] as Element);
    fireEvent.click(await screen.findByRole("menuitem", { name: T.replies.remove }));
    await waitFor(() => expect(puts()).toEqual({ texts: ["합성: 오후에 돼요"] }));

    fireEvent.click(await screen.findByRole("button", { name: "합성: 오후에 돼요" }));
    await waitFor(async () =>
      expect(((await field()) as HTMLTextAreaElement).value).toBe("합성: 오후에 돼요"),
    );
    expect(messages()).toEqual([]);
    expect(sent("POST /me/conversations/c1/typing")).toEqual([]);
  });
});

describe("답장과 찾기", () => {
  it("글 하나에 답하면 무엇에 답하는지 보이고, 그 순번과 함께 가요", async () => {
    write = (text) =>
      Response.json({
        ...(said(3, text, true) as object),
        reply_to: {
          number: 2,
          mine: false,
          text: "합성: 아직 있어요",
          photos: 0,
          listing: false,
          unsent: false,
        },
      });
    open();
    await field();
    const buttons = screen.getAllByRole("button", { name: "이 글에서 할 일" });
    fireEvent.click(buttons.at(-1) as Element);
    fireEvent.click(await screen.findByRole("menuitem", { name: T.reply }));
    expect(await screen.findAllByText("합성: 아직 있어요")).toHaveLength(2);
    await waitFor(async () => expect(document.activeElement).toBe(await field()));
    await writes("합성: 그럼 갈게요");
    await waitFor(() =>
      expect(sent("POST /me/conversations/c1/messages")).toEqual([
        { text: "합성: 그럼 갈게요", reply_to: 2 },
      ]),
    );
    await writes("합성: 하나 더요");
    await waitFor(() =>
      expect(sent("POST /me/conversations/c1/messages").at(-1)).toEqual({
        text: "합성: 하나 더요",
      }),
    );
  });

  it("찾은 글을 누르면 지난 글을 읽어 그 자리로 가고, 적던 글은 남아요", async () => {
    const scroll = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => {});
    page = { ...page, more: true, messages: [said(7, "합성: 나중 글")] };
    older = [said(1, "합성: 층고는 9미터예요")];
    found = older;
    open();
    fireEvent.change(await field(), { target: { value: "합성: 적던 글" } });
    press(T.talk.more);
    fireEvent.click(await screen.findByRole("menuitem", { name: T.talk.find }));
    await seek(T.findIn.label, "층고");
    fireEvent.click(await screen.findByRole("button", { name: /층고는 9미터예요/ }));
    await waitFor(() => expect(document.querySelector(".chat__item--found")).toBeTruthy());
    expect(document.querySelector(".chat__item--found")?.textContent).toContain("층고는 9미터");
    expect(scroll).toHaveBeenCalled();
    expect(((await field()) as HTMLTextAreaElement).value).toBe("합성: 적던 글");
    scroll.mockRestore();
  });

  it("목록은 상대 이름이나 주소로 찾고, 없으면 없다고 말해요", async () => {
    show(<Contact>{null}</Contact>);
    await screen.findByRole("searchbox", { name: T.search.label });
    talks = [];
    await seek(T.search.label, "다다동");
    expect(await screen.findByText(T.search.none)).toBeTruthy();
    expect(screen.getByRole("searchbox", { name: T.search.label })).toBeTruthy();
  });
});

describe("사진", () => {
  it("대화의 「더 보내기」에서 골라요", async () => {
    open();
    await field();
    press("더 보내기");
    expect(await screen.findByRole("menuitem", { name: "사진" })).toBeVisible();
  });

  it("준비가 끝나기 전에 보내도 글과 사진이 함께 가고, 못 여는 파일은 빠져요", async () => {
    // 시험의 브라우저는 그림을 열지 못해요.
    vi.stubGlobal("createImageBitmap", async (file: File) => {
      if (!file.type.startsWith("image/")) throw new Error("그림이 아니에요");
      return { width: 4, height: 3, close: () => {} };
    });
    vi.spyOn(URL, "createObjectURL").mockImplementation((file) => `blob:${(file as File).name}`);
    const onSay = vi.fn();
    show(
      <>
        <Write name="gongzzang:talk:c" onSay={onSay} />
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
    expect(
      await screen.findByText("둘.txt 파일은 사진으로 열리지 않아요. 다른 사진을 골라 주세요"),
    ).toBeTruthy();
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

  it("많이 묻는 말을 누르면 보내지 않고 적는 칸에 붙여요", async () => {
    talks = [];
    begin();
    const box = (await field()) as HTMLTextAreaElement;
    expect(screen.queryByRole("button", { name: T.first.build })).toBeNull();
    press(T.first.power);
    press(T.first.power);
    expect(box.value).toBe(`${T.talk.hello} ${T.first.power}`);
    expect(sent("POST /me/conversations")).toEqual([]);
  });

  it("나누던 대화가 있으면 새로 시작하지 않고 그리로 가요", async () => {
    begin();
    await waitFor(() => expect(router.replace).toHaveBeenLastCalledWith("/me/contact/c1"));
    expect(sent("POST /me/conversations")).toEqual([]);
  });
});
