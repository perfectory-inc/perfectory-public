/// <reference types="vite/types/importMeta.d.ts" />
/**
 * 화면이 읽는 것을 하나씩 못 읽게 해요. 화면은 못 읽었다고 말하고 나머지는 그대로 보여야 해요: 말없이 비거나, 없다고 하거나, 다른
 * 사람의 화면이 되면 떨어져요. 한 쪽씩 읽는 목록은 다음 쪽도 읽는 것 하나라, 받은 것이 남는지도 봐요.
 */

import { Panel, PanelSection } from "@perfectory/ui";
import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import type { ReactNode } from "react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { BLANK } from "@/lib/listings/answers";
import { makeQueryClient } from "@/lib/query";
import { SignedInProvider } from "@/lib/session/signed-in";
import { Board } from "@/parts/board";
import { Find } from "@/screens/find/find";
import { Opened, type PANELS } from "@/screens/find/opened";
import { AppShell } from "@/screens/frame/app-shell";
import { MemberProvider } from "@/screens/frame/member";
import { Invited } from "@/screens/gate/invite";
import { newDraft } from "@/screens/sell/new-listing";
import { FindIn } from "@/screens/talks/find-in";
import { Meet } from "@/screens/talks/meet";
import { MyPhone, Offers, Replies } from "@/screens/talks/more-asks";
import { useMapStore } from "@/stores/map";
import { PNU } from "../../selling";
import { InView, words } from "../../show";
import {
  BUILDING,
  COMPLEX,
  COURT,
  listingId,
  ONBID,
  talk,
  type Who,
  worldAnswer,
} from "../../world";

const here = vi.hoisted(() => ({
  url: new URL("http://localhost/"),
  params: {} as Record<string, string>,
}));
vi.mock("next/navigation", () => ({
  usePathname: () => here.url.pathname,
  useSearchParams: () => here.url.searchParams,
  useParams: () => here.params,
  useSelectedLayoutSegments: () => here.url.pathname.split("/").slice(3),
  useSelectedLayoutSegment: () => here.url.pathname.split("/")[3] ?? null,
  useRouter: () => ({ push() {}, replace() {}, back() {}, refresh() {}, prefetch() {} }),
  redirect: (to: string) => {
    throw new Error(`redirected to ${to}`);
  },
}));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: ReactNode }) => children,
  MapArea: ({ children }: { children?: ReactNode }) => children ?? null,
}));

type Loaded = { default: (props: object) => ReactNode | Promise<ReactNode> };
const PAGES = import.meta.glob<Loaded>("/app/**/page.tsx");
const LAYOUTS = import.meta.glob<Loaded>("/app/**/layout.tsx");
/** 앱의 틀 안에서 여는 화면들. */
const FRAMES = /^\/app\/\((authenticated|browse)\)\//;
const pages = Object.keys(PAGES).filter((path) => FRAMES.test(path));

interface Shown {
  /** 여는 주소. */
  readonly at: string;
  readonly who: Who;
  /** 같은 주소의 화면이 여럿이면 어느 것인지. */
  readonly what?: string;
  /** 그 주소의 화면 말고 이것만 세워요. */
  readonly ui?: ReactNode;
  /** 열기 전에 이 창에 남아 있던 것. */
  readonly kept?: Readonly<Record<string, string>>;
  readonly phone?: boolean;
  /** 세운 뒤에 하는 일. 두 번 해도 한 번 한 것과 같아야 해요. */
  readonly does?: () => void;
}

const ONE = listingId(1);
const FACTORY = {
  ...BLANK,
  category: "factory",
  deal_type: "sale",
  scope: "all",
  sale_price_krw: 480_000_000,
  places: [{ pnu: PNU, utilities: {}, spaces: [{ pnu: PNU, building_register_key: "99999-1" }] }],
};
/** 매물을 올리다가 `step` 에 온 화면. */
const writing = (step: string, own: object = {}): Shown => ({
  at: "/listings/new",
  who: "business",
  what: step,
  kept: {
    [newDraft("m")]: JSON.stringify({ answers: { ...FACTORY, ...own }, step, fixing: false }),
  },
});
const nothing = () => {};
/** 대화에서 누르면 그 판 안에 열리는 것 하나. */
const inTalk = (what: string, who: Who, asked: ReactNode): Shown => ({
  at: "/me/contact/c1",
  who,
  what,
  ui: (
    <Board
      opened={
        <Panel title="합성 판">
          <PanelSection>{asked}</PanelSection>
        </Panel>
      }
    />
  ),
});

const SCREENS: readonly Shown[] = [
  { at: "/listings", who: "guest" },
  { at: "/listings?layer=complex", who: "guest" },
  { at: "/listings", who: "guest", what: "phone", phone: true },
  {
    at: "/listings",
    who: "guest",
    what: "phone, one pressed on the map",
    phone: true,
    does: () => act(() => useMapStore.setState({ picked: ONE })),
  },
  { at: `/listings?p=parcel:${PNU}.summary`, who: "guest", what: "phone", phone: true },
  { at: `/listings/${ONE}`, who: "guest" },
  { at: "/listings/new", who: "guest" },
  { at: "/listings/new", who: "office" },
  writing("address"),
  writing("part", { scope: "part" }),
  writing("facility"),
  {
    ...writing("facility", { places: [{ pnu: PNU, utilities: {}, spaces: null }] }),
    what: "facility, before the register says what stands there",
  },
  writing("check"),
  { ...writing("check"), at: "/listings/new?lead=l1", who: "office" },
  { at: "/me", who: "guest" },
  { at: "/me", who: "office" },
  { at: "/me/terms", who: "guest" },
  { at: "/me/leave", who: "guest" },
  { at: "/me/business", who: "guest" },
  { at: "/me/business?more", who: "business" },
  {
    at: "/me/business?more",
    who: "business",
    what: "a certificate uploaded",
    kept: { "gongzzang:business-certificate": "d1" },
  },
  { at: "/me/business/business", who: "business" },
  { at: "/me/business/brokerage", who: "office" },
  { at: "/me/business/brokerage/invite", who: "office" },
  { at: "/me/business/brokerage/people/x", who: "office" },
  { at: "/me/sell", who: "guest" },
  { at: "/me/sell", who: "business" },
  { at: "/me/sell", who: "office" },
  { at: "/me/listings", who: "business" },
  { at: "/me/listings", who: "office" },
  { at: `/me/listings/${ONE}`, who: "business" },
  { at: `/me/listings/${ONE}`, who: "office" },
  { at: `/me/listings/${ONE}?edit=price`, who: "business" },
  { at: `/me/listings/${ONE}?edit=address`, who: "business" },
  { at: `/me/listings/${ONE}?edit=facility`, who: "business" },
  { at: `/me/listings/${ONE}?papers`, who: "business" },
  { at: `/me/listings/${ONE}?hand-over`, who: "office" },
  { at: "/me/listings/hand-over", who: "office" },
  { at: "/me/listings/answer", who: "office" },
  { at: "/me/bookmarks", who: "guest" },
  { at: "/me/bookmarks?see=complex", who: "guest" },
  { at: "/me/notifications", who: "guest" },
  { at: "/me/contact", who: "guest" },
  { at: "/me/contact?see=deal", who: "guest" },
  { at: "/me/contact/c1", who: "guest" },
  { at: "/me/contact/c1", who: "office" },
  {
    ...inTalk(
      "find",
      "guest",
      <FindIn id="c1" name="합성 중개" onBack={nothing} onGo={nothing} going={false} />,
    ),
    does: () => {
      const box = screen.getByRole("searchbox");
      fireEvent.change(box, { target: { value: "아직" } });
      fireEvent.keyDown(box, { key: "Enter" });
      fireEvent.keyUp(box, { key: "Enter" });
    },
  },
  inTalk("meet", "guest", <Meet talk={talk(1)} from={{}} onDone={nothing} />),
  inTalk("offer", "guest", <Offers but={undefined} onPick={nothing} />),
  inTalk("offer", "office", <Offers but={undefined} onPick={nothing} />),
  inTalk("phone", "guest", <MyPhone onSend={nothing} />),
  inTalk("replies", "guest", <Replies onPick={nothing} onWrite={nothing} />),
  { at: "/me/contact/deal/r1", who: "guest" },
  { at: "/me/contact/deal/r2", who: "guest" },
  { at: "/me/contact/deal/r3", who: "guest" },
  { at: `/me/contact/new?listing=${ONE}`, who: "guest" },
  { at: "/me/help", who: "guest" },
  { at: "/me/help?more", who: "guest" },
  { at: "/me/help?edit=r3", who: "guest" },
  { at: "/me/help?like=r1", who: "guest" },
  { at: "/me/agent", who: "guest" },
  {
    at: "/me/agent",
    who: "guest",
    what: "leaseback",
    kept: {
      "gongzzang:deal:sell:m:new": JSON.stringify({
        said: { which: "new", answers: FACTORY, how: "leaseback", leave: "2027-06-01", note: "" },
        on: { id: "how", fixing: false },
      }),
    },
  },
  { at: "/me/agent?edit=r2", who: "guest" },
  { at: "/me/agent?like=r2", who: "guest" },
  { at: `/me/agent?listing=${ONE}`, who: "business" },
  { at: "/me/leads", who: "office" },
  { at: "/me/leads/l1", who: "office" },
  { at: "/me/leads/l1?propose", who: "office" },
  { at: "/me/leads/areas", who: "office" },
  ...(["guest", "business", "office"] as const).map(
    (who): Shown => ({
      at: "/me",
      who,
      what: "menu",
      ui: (
        <AppShell name="합성 사람" phone={false}>
          {null}
        </AppShell>
      ),
    }),
  ),
  { at: "/invite/K7QM2XRD", who: "guest", ui: <Invited code="K7QM2XRD" name="합성 사람" /> },
];

/** 주소의 `?p=` 가 여는 판마다 하나 이상. */
const OPENED: Record<keyof typeof PANELS, readonly string[]> = {
  "parcel.summary": [PNU],
  "parcel.trades": [PNU],
  "building.summary": [`${PNU}-${BUILDING.id}`],
  "sale.summary": [`${PNU}-court-${COURT}-1`, `${PNU}-onbid-${ONBID}`],
  "complex.summary": [COMPLEX],
  "town.summary": [PNU.slice(0, 8)],
  "listing.summary": [1, 3, 4, 5].map(listingId),
  "report.summary": [ONE],
  "entrust.summary": [ONE],
};
const OPENED_PANELS = Object.entries(OPENED).flatMap(([view, ids]) =>
  ids.flatMap((id) =>
    (["guest", "office"] as const).map((who): Shown => {
      const [kind, name] = view.split(".");
      return {
        at: `/listings?p=${kind}:${id}.${name}`,
        who,
        ui: <Board opened={<Opened entry={{ kind, id, view: name } as never} />} />,
      };
    }),
  ),
);

/** 그 주소를 그리는 파일과 주소의 칸들. */
function pageAt(path: string): { page: string; params: Record<string, string> } {
  const found = pages
    .flatMap((page) => {
      const names: string[] = [];
      const like = page
        .replace("/app", "")
        .replace("/page.tsx", "")
        .replace(/\/\([^)]+\)/g, "")
        .replace(/\[(\w+)\]/g, (_, name) => {
          names.push(name);
          return "([^/]+)";
        });
      const at = new RegExp(`^${like}$`).exec(path);
      return at ? [{ page, names, at }] : [];
    })
    .toSorted((a, b) => a.names.length - b.names.length)[0];
  if (!found) throw new Error(`no page at ${path}`);
  return {
    page: found.page,
    params: Object.fromEntries(found.names.map((name, n) => [name, found.at[n + 1] ?? ""])),
  };
}

/** 지금 주소의 화면과 그것을 감싼 것들. 앱의 틀은 뺐어요. */
async function screenHere(): Promise<ReactNode> {
  const { page, params } = pageAt(here.url.pathname);
  const load = async (of: typeof PAGES, path: string, props: object) => {
    const loaded = await of[path]?.();
    return loaded?.default(props);
  };
  let drawn = await load(PAGES, page, {
    params: Promise.resolve(params),
    searchParams: Promise.resolve(Object.fromEntries(here.url.searchParams)),
  });
  const folders = page.split("/").slice(0, -1);
  for (let depth = folders.length; depth > 3; depth--) {
    const layout = `${folders.slice(0, depth).join("/")}/layout.tsx`;
    if (LAYOUTS[layout]) drawn = await load(LAYOUTS, layout, { children: drawn });
  }
  if (!page.startsWith("/app/(browse)")) return drawn;
  return (
    <>
      {drawn}
      <Find />
    </>
  );
}

const nameOf = ({ at, who, what }: Shown) => [at, who, what].filter(Boolean).join(" ");

/** 못 읽어도 말하지 않는 것. 보이는 것이 다 읽었을 때와 한 글자도 다르지 않아야 해요. */
const QUIET: readonly { readonly on: RegExp; readonly lost: RegExp; readonly why: string }[] = [
  {
    on: /pressed on the map$/,
    lost: /^\/v1\/listings(\/count)?(\?|$)/,
    why: "고른 매물 뒤에 가려진 목록의 것이에요. 고른 매물을 닫으면 말해요",
  },
  {
    on: /^\/listings\/new/,
    lost: /\/posting-restriction$/,
    why: "매물을 못 올리는 사무소면 올릴 때 서버가 까닭과 함께 거절해요",
  },
  {
    on: /^\/listings(\/0|\?p=(listing|parcel):)/,
    lost: /^\/v1\/places\/p_\d+$/,
    why: "같은 땅을 번호로 물은 답이 대신해요",
  },
  {
    on: /^\/me\/bookmarks/,
    lost: /^\/v1\/me\/interests\?target_kind=/,
    why: "다른 탭의 것이에요. 그 탭을 열면 말해요",
  },
  {
    on: /^\/me\/(help(\?more)?|agent) /,
    lost: /^\/v1\/me\/consents\/actions\/deal_request$/,
    why: "마지막 물음의 것이에요. 거기서 말해요",
  },
];

/** 다 읽었을 때는 없지만 참인 말. 모르는 것은 빼고 아는 것만 말해요. */
const STILL_TRUE: readonly RegExp[] = [
  // 접힌 줄의 요점을 몰라요.
  /^펼쳐서 보기$/,
  // 함께 선 다른 필지를 몰라 적힌 주소만 말해요.
  /^(적힌|이) 주소만 /,
  // 대장의 연면적을 몰라 동의 수만 말해요.
  /^건축물대장에 \d+동\. /,
  // 매물의 주소를 몰라 만날 곳을 먼저 적어 두지 못해요.
  /^만날 곳은 상대와 정해 주세요\.$/,
  // 이름을 몰라요.
  /저희 중개법인/,
  /^내 공장 팔기$/,
  /^\d+곳$/,
  /^근처 .*실거래$/,
  /^매물 더 보기$/,
];

const { reload } = words.frame.waiting;
/** 못 읽었다고 말하는 글들. */
const SAYING: readonly string[] = [
  words.frame.waiting.failed,
  reload,
  ...Object.values(words.sell.register),
];
/** 보이는 글들. 못 읽은 것의 이름은 빼요. */
const textsOf = (at: Element): string[] => {
  const walk = document.createTreeWalker(at, NodeFilter.SHOW_TEXT);
  const texts: string[] = [];
  while (walk.nextNode()) {
    const text = walk.currentNode.textContent?.trim();
    if (text && !walk.currentNode.parentElement?.closest(".lost")) texts.push(text);
  }
  return texts;
};
const times = (texts: readonly string[], said: string) =>
  texts.filter((text) => text.includes(said)).length;
/** 못 읽었다고 말하는지. 그림뿐인 단추(하트)는 이름으로 말해요. */
const says = (at: Element) =>
  /불러오지 못/.test(at.textContent ?? "") ||
  at.querySelector(`button[aria-label$="${reload}"]`) !== null;
/** 화면의 판들. 판이 없는 화면은 통째로 하나예요. */
const parts = (): Element[] => {
  const panels = [...document.querySelectorAll(".panel")];
  return panels.length > 0 ? panels : [document.body];
};

/** 화면 하나를 세워요. `lost` 는 못 읽고, `held` 는 답이 오지 않아요. */
async function open(
  { at, who, ui, kept = {}, phone = false, does }: Shown,
  { lost, held }: { readonly lost?: string; readonly held?: string } = {},
) {
  here.url = new URL(at, "http://localhost");
  here.params = ui ? {} : pageAt(here.url.pathname).params;
  window.history.replaceState(null, "", at);
  localStorage.clear();
  sessionStorage.clear();
  for (const [name, value] of Object.entries(kept)) sessionStorage.setItem(name, value);
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: phone && query.includes("max-width"),
    addEventListener: nothing,
    removeEventListener: nothing,
  }));
  // 지도를 못 그리는 브라우저예요: 전국을 봐요.
  useMapStore.setState({ ...useMapStore.getInitialState(), box: null, complexes: null }, true);

  const asked = new Set<string>();
  const strange = new Set<string>();
  let now = lost;
  let asking = 0;
  const answer = async (url: string, call: string) => {
    if (call === now) return Response.json({ code: "unavailable" }, { status: 503 });
    const said = await worldAnswer(url, who);
    if (!said) strange.add(call);
    return said ?? new Response(null, { status: 404 });
  };
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, { method = "GET" }: RequestInit = {}) => {
    const url = String(input instanceof Request ? input.url : input);
    if (method !== "GET") return new Response(null, { status: 204 });
    const { pathname, search } = new URL(url, "http://localhost");
    const call = pathname.replace("/api/platform", "") + search;
    asked.add(call);
    if (call === held) return new Promise<never>(() => {});
    asking++;
    try {
      return await answer(url, call);
    } finally {
      asking--;
    }
  });
  const client = makeQueryClient();
  const { queries, ...others } = client.getDefaultOptions();
  client.setDefaultOptions({ ...others, queries: { ...queries, retry: false } });
  render(
    <NextIntlClientProvider locale="ko" timeZone="Asia/Seoul" messages={words}>
      <QueryClientProvider client={client}>
        <SignedInProvider signedIn>
          <MemberProvider membership={null} belongings={null}>
            {ui ?? (await screenHere())}
          </MemberProvider>
        </SignedInProvider>
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );

  /** 물은 것이 다 오고, 회색 자리가 없고, 더 바뀌지 않을 때까지. */
  const still = async () => {
    let changed = false;
    const watch = new MutationObserver(() => {
      changed = true;
    });
    watch.observe(document.body, {
      subtree: true,
      childList: true,
      characterData: true,
      attributes: true,
    });
    const until = performance.now() + 5000;
    for (let same = 0; same < 3 && performance.now() < until; same++) {
      changed = false;
      await act(async () => new Promise((then) => setTimeout(then, 4)));
      if (changed || asking > 0 || (!held && document.querySelector(".skeleton"))) same = -1;
    }
    watch.disconnect();
  };
  const settle = async () => {
    await still();
    if (!does) return;
    does();
    await still();
  };
  await settle();
  return {
    asked: [...asked],
    strange: [...strange],
    /** 이제는 읽혀요. 다시 불러오기를 모두 눌러요. */
    again: async () => {
      now = undefined;
      for (const button of document.querySelectorAll("button"))
        if ((button.ariaLabel ?? button.textContent)?.endsWith(reload)) fireEvent.click(button);
      await settle();
    },
  };
}

/** `lost` 하나를 못 읽은 화면에서 잘못된 것들. */
async function wrongWithout(lost: string, shown: Shown, whole: readonly Element[]) {
  const wrong: string[] = [];
  const had = whole.flatMap(textsOf);
  const { again } = await open(shown, { lost });
  const drawn = parts();
  const quiet = QUIET.some((one) => one.on.test(nameOf(shown)) && one.lost.test(lost));
  if (!quiet && !drawn.some(says)) wrong.push("말이 없어요");
  for (const part of drawn) {
    if (!says(part) && !whole.some(({ textContent }) => textContent === part.textContent))
      wrong.push(`말없이 달라졌어요: ${part.textContent}`);
  }
  const left = drawn.flatMap(textsOf);
  // 못 읽었다고 말하는 판의 제목은 무엇을 읽던 판인지예요.
  const titles = drawn
    .filter(says)
    .flatMap((part) => [
      ...part.querySelectorAll(".panel__head, .panel__count-title, .panel-section__question h3"),
    ])
    .flatMap(textsOf);
  const fresh = left.filter(
    (text) =>
      // 없다는 말은 하나라도 늘면 안 돼요.
      times(had, text) < (/없/.test(text) ? times(left, text) : 1) &&
      ![...SAYING, ...titles].includes(text) &&
      !STILL_TRUE.some((one) => one.test(text)),
  );
  if (fresh.length > 0) wrong.push(`없던 말이 생겼어요: ${fresh.join(" / ")}`);
  await again();
  const back = parts().map(({ textContent }) => textContent);
  if (back.join() !== whole.map(({ textContent }) => textContent).join())
    wrong.push(`다시 불러와도 다르게 보여요: ${back.join(" ‖ ")}`);
  cleanup();
  if (lost.includes("page_token=")) {
    await open(shown, { held: lost });
    const gone = parts()
      .flatMap(textsOf)
      .filter((text) => !left.includes(text));
    if (gone.length > 0) wrong.push(`받은 것이 없어졌어요: ${gone.join(" / ")}`);
    cleanup();
  }
  return wrong.map((what) => `${lost} → ${what}`);
}

beforeAll(async () => {
  const inside = Object.keys(LAYOUTS).filter((path) => FRAMES.test(path));
  await Promise.all([
    ...pages.map((path) => PAGES[path]?.()),
    ...inside.filter((path) => path.split("/").length > 4).map((path) => LAYOUTS[path]?.()),
  ]);
}, 100_000);
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: new Date("2026-12-28T03:00:00Z") });
  vi.stubGlobal("IntersectionObserver", InView);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

it("stands up every page of the frame", () => {
  const stood = new Set(
    SCREENS.filter(({ ui }) => !ui).map(({ at }) => pageAt(at.split("?")[0] ?? "").page),
  );
  expect(pages.filter((page) => !stood.has(page))).toEqual([]);
});

const ALL = [...SCREENS, ...OPENED_PANELS].map((shown) => [nameOf(shown), shown] as const);
it.each(ALL)("%s", { timeout: 120_000 }, async (_name, shown) => {
  const { asked, strange } = await open(shown);
  const whole = parts().map((part) => part.cloneNode(true) as Element);
  const waits = document.querySelectorAll(".skeleton").length;
  cleanup();
  const wrong: string[] = [];
  for (const lost of asked) wrong.push(...(await wrongWithout(lost, shown, whole)));
  // 앞의 셋이 다르면 견줄 바탕이 틀린 것이에요: 지어낸 세상이 모르는 것을 물었거나, 다 읽었는데도 다 보이지 않았어요.
  expect({ strange, waits, says: whole.some(says), wrong }).toEqual({
    strange: [],
    waits: 0,
    says: false,
    wrong: [],
  });
});
