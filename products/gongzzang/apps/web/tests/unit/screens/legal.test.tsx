/** 누구나 보는 글: 어느 판을 보이는지, 기관이 빠짐없이 나오는지, 어느 화면에서나 갈 수 있는지. */

import {
  type ConsentTerms,
  consentTermsVersion,
  consentTermsVersions,
} from "@perfectory/platform/member";
import { cleanup, screen, within } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { renderToString } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import institutions from "@/lib/data-sources.json";
import { readTerms } from "@/lib/session/membership-terms";
import { AppShell } from "@/screens/frame/app-shell";
import { NeedLogin } from "@/screens/frame/need-login";
import { GateFrame } from "@/screens/gate/gate-frame";
import { Company } from "@/screens/legal/company";
import { Sources } from "@/screens/legal/sources";
import { Terms } from "@/screens/legal/terms";
import { MePanel } from "@/screens/me/me-panel";
import { framed, show, words } from "../../show";

vi.mock("next/navigation", () => ({
  usePathname: () => "/me",
  useSearchParams: () => new URLSearchParams(),
  useRouter: () => ({}),
}));

vi.mock("next/headers", () => ({ headers: async () => new Headers() }));
vi.mock("@perfectory/platform/member", async (original) => ({
  ...(await original<object>()),
  consentTermsVersion: vi.fn(),
  consentTermsVersions: vi.fn(),
}));

const T = words.legal;

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const version = (terms_id: string, effective_from: string): ConsentTerms => ({
  terms_id,
  kind: "terms_of_service",
  title: "합성 이용약관",
  effective_from,
  major: true,
  body: `${terms_id}의 글`,
  recipients: [],
  refusal_right: "",
  refusal_consequence: "",
});
const NEXT = version("next", "2027-04-01");
const NOW = version("now", "2027-02-01");
const PAST = version("past", "2027-01-18");
const ALL = [NEXT, NOW, PAST];

it.each([
  ["고르지 않으면 지금의 판", ALL, undefined, "now", "2027년 2월 1일부터 적용하고 있어요"],
  ["지난 판", ALL, "past", "past", "2027년 1월 18일부터 적용했던 지난 글이에요"],
  ["예정된 판", ALL, "next", "next", "2027년 4월 1일부터 적용돼요"],
  ["없는 판의 주소면 지금의 판", ALL, "x", "now", "2027년 2월 1일부터 적용하고 있어요"],
  ["시행한 판이 없으면 먼저 시행할 판", [NEXT], undefined, "next", "2027년 4월 1일부터 적용돼요"],
])("약관: %s", async (_, versions, of, body, when) => {
  // 한국은 이미 2월 1일이에요.
  vi.useFakeTimers({ toFake: ["Date"], now: new Date("2027-01-31T15:00:00Z") });
  // 목록은 글 없이 오고, 글은 고른 판의 것만 읽어요.
  const other: ConsentTerms = { ...NOW, terms_id: "other", kind: "privacy_policy" };
  const rows = [other, ...versions].map(({ body: _body, ...row }) => row);
  vi.mocked(consentTermsVersions).mockResolvedValue({ data: rows } as never);
  vi.mocked(consentTermsVersion).mockImplementation((async ({ path }: never) => ({
    data: versions.find(({ terms_id }) => terms_id === (path as { terms_id: string }).terms_id),
  })) as never);
  show(<Terms name="terms" {...(await readTerms("terms_of_service", of))} />);
  expect(screen.getByText(`${body}의 글`)).toBeTruthy();
  expect(screen.getByText(when)).toBeTruthy();
  const others = versions.length > 1 ? screen.getAllByRole("link") : [];
  expect(others.map((link) => link.getAttribute("href"))).toEqual(
    versions.length > 1 ? versions.map(({ terms_id }) => `/terms?of=${terms_id}`) : [],
  );
});

it("낸 판이 없으면 준비하고 있다고 말해요", () => {
  show(<Terms name="privacy" versions={[]} shown={null} />);
  expect(screen.getByRole("heading", { name: T.privacy })).toBeTruthy();
  expect(screen.getByText(T.soon)).toBeTruthy();
});

it("회사 정보: 비어 있는 동안에는 준비하고 있다고 말하고, 적은 줄만 보여요", () => {
  show(<Company />);
  expect(screen.getByText(T.soon)).toBeTruthy();
  cleanup();
  const about = { ...T.about, name: { ...T.about.name, is: "합성 회사" } };
  show(
    <NextIntlClientProvider locale="ko" messages={{ ...words, legal: { ...T, about } }}>
      <Company />
    </NextIntlClientProvider>,
  );
  expect(screen.queryByText(T.soon)).toBeNull();
  expect(screen.getAllByRole("term").map((name) => name.textContent)).toEqual([T.about.name.label]);
  expect(screen.getByText("합성 회사")).toBeTruthy();
});

it("자료 출처: 목록의 기관과 사이트, 자료 이름이 모두 나와요", () => {
  show(<Sources />);
  for (const { institution, sites } of institutions) {
    const place = screen.getByRole("heading", { name: institution }).closest("section");
    for (const { site, datasets } of sites) {
      const said = within(place as HTMLElement);
      expect(said.getByRole("link", { name: site })).toBeTruthy();
      expect(said.getByText(datasets.join(", "))).toBeTruthy();
    }
  }
});

const inApp = (phone: boolean, page: React.ReactNode) => (
  <AppShell name={null} phone={phone}>
    {page}
  </AppShell>
);

it.each([
  ["옆 메뉴", 1, inApp(false, <NeedLogin />)],
  // 휴대폰에는 옆 메뉴가 안 보여요(CSS). 내 정보의 판 끝에 하나 더 있어요.
  ["휴대폰의 로그인 전", 2, inApp(true, <NeedLogin />)],
  ["휴대폰의 내 정보", 2, inApp(true, <MePanel />)],
  ["로그인과 가입", 1, <GateFrame key="gate">{null}</GateFrame>],
])("네 글로 가는 길이 있어요: %s", (_, times, ui) => {
  const drawn = renderToString(framed(ui));
  for (const address of ["/terms", "/privacy", "/company", "/sources"])
    expect(drawn.split(`href="${address}" target="_blank"`).length - 1).toBe(times);
});
