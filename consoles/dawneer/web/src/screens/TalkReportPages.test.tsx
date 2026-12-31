// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import { type ConversationMessage, type ConversationReport, type ConversationReportCase, DawneerClient } from "../api/client";
import { TalkReportListPage, TalkReportPage } from "./TalkReportPages";

afterEach(cleanup);

const id = (n: number) => `00000000-0000-7000-8000-${String(n).padStart(12, "0")}`;
const report: ConversationReport = {
  report_id: id(1),
  number: 4,
  reason: "personal_data",
  reporter_member_id: id(11),
  writer_member_id: id(12),
  writer_staff_id: null,
  reports_of_writer: 3,
  reported_at: "2026-12-24T03:00:00Z",
  decision: null,
};
const said = (number: number, text: string, more: Partial<ConversationMessage> = {}): ConversationMessage => ({
  number,
  text,
  mine: false,
  by_me: false,
  idempotency_key: null,
  author: null,
  photos: [],
  unsent: false,
  unsend_until: null,
  visit: null,
  listing: null,
  reply_to: null,
  sent_at: "2026-12-24T01:02:00Z",
  ...more,
});
const seen: ConversationReportCase = {
  report,
  memo: "합성: 남의 신분증 같아요",
  messages: [
    said(3, "합성: 언제 볼 수 있나요?", { mine: true, by_me: true }),
    said(4, "합성: 이걸 보세요", { unsent: true, photos: [{ photo_id: id(21), width: 1200, height: 900 }] }),
    said(5, "합성: 확인할게요", { mine: true, author: { name: "한보기", division: "소속공인중개사" } }),
  ],
};

/** The screens over a client whose answers are these, the newest last for each path. */
function show(page: (client: DawneerClient) => React.ReactNode, answers: (path: string, init: RequestInit) => [number, unknown]) {
  const asked = vi.fn(async (path: RequestInfo | URL, init: RequestInit = {}) => {
    if (String(path).includes("staff-names")) return Response.json([]);
    const [status, body] = answers(String(path), init);
    return Response.json(body, { status });
  });
  const client = new DawneerClient(
    { sub: "1", name: "한보기", email: "s@example.test", roles: ["Operator"], can: [], csrf: "x", gongzzang: "https://site.example.test", photos: "https://api.example.test", ends_in_seconds: 1800 },
    asked as typeof fetch,
  );
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{page(client)}</QueryClientProvider>
    </I18nProvider>,
  );
  return asked;
}
const row = (name: string) => within(screen.getByText(name, { selector: "dt" }).parentElement as HTMLElement);

it("lists reports with who wrote the message, a member or one of our own staff", async () => {
  const staffs = { ...report, report_id: id(2), reason: "abuse" as const, writer_member_id: null, writer_staff_id: "77" };
  show((client) => <TalkReportListPage client={client} />, () => [200, { items: [report, staffs], next_page_token: null }]);
  expect((await screen.findByRole("link", { name: "다른 사람의 개인정보" })).getAttribute("href")).toBe(`/talk-reports/${id(1)}`);
  expect(screen.getByRole("link", { name: /^회원 / }).getAttribute("href")).toBe(`/members/${id(12)}`);
  expect(await screen.findByText(/^담당자 직원/)).toBeTruthy();
});

it("shows the reported message though its writer took it back, whose each message is, and its photo", async () => {
  show((client) => <TalkReportPage client={client} reportId={id(1)} />, () => [200, seen]);
  const log = within(await screen.findByRole("log"));
  expect(log.getByText("신고된 글 · 상대 · 쓴 사람이 지움")).toBeTruthy();
  expect(log.getByText("합성: 이걸 보세요")).toBeTruthy();
  expect(log.getByText("신고한 회원")).toBeTruthy();
  expect(log.getByText("신고한 회원 쪽 · 한보기 소속공인중개사")).toBeTruthy();
  // Nobody here is the reader.
  expect(log.queryByText("나:")).toBeNull();
  expect(log.getByRole("button", { name: "사진 크게 보기" }).querySelector("img")?.getAttribute("src")).toBe(
    `/api/member/staff/conversation-reports/${id(1)}/photos/${id(21)}?size=small`,
  );
  expect(row("신고된 글").getByText("합성: 이걸 보세요 · 사진 1장")).toBeTruthy();
  expect(row("회원이 덧붙인 말").getByText("합성: 남의 신분증 같아요")).toBeTruthy();
});

it("says so when the reported message is no longer kept", async () => {
  show((client) => <TalkReportPage client={client} reportId={id(1)} />, () => [200, { ...seen, memo: null, messages: [] }]);
  await screen.findByText("보관 기간이 끝나 보일 글이 없습니다.");
  expect(row("신고된 글").getByText(/지워진 글입니다/)).toBeTruthy();
  expect(row("회원이 덧붙인 말").getByText("없음")).toBeTruthy();
});

it("records one decision after saying what it does not do, then shows it instead of the buttons", async () => {
  const decision = { decision: "acted", decided_by: "78", decided_at: "2026-12-25T01:00:00Z" };
  const asked = show(
    (client) => <TalkReportPage client={client} reportId={id(1)} />,
    (path) => (path.endsWith("/decision") ? [200, { ...report, decision }] : [200, seen]),
  );
  await userEvent.click(await screen.findByRole("button", { name: "조치함" }));
  const dialog = within(screen.getByRole("alertdialog"));
  expect(dialog.getByText(/회원을 정지하지는 않습니다/)).toBeTruthy();
  await userEvent.click(dialog.getByRole("button", { name: "조치함" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  expect(row("결정").getByText("조치함")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "문제 없음" })).toBeNull();
  const [path, init] = asked.mock.calls.find(([, { method } = {}]) => method === "POST") ?? [];
  expect([path, init?.body]).toEqual([`/api/member/staff/conversation-reports/${id(1)}/decision`, '{"decision":"acted"}']);
});

it("shows the decision another staff member made first", async () => {
  let decided = false;
  show(
    (client) => <TalkReportPage client={client} reportId={id(1)} />,
    (path) => {
      if (path.endsWith("/decision")) {
        decided = true;
        return [409, { error: "", code: "report_decided" }];
      }
      const decision = { decision: "no_problem" as const, decided_by: "79", decided_at: "2026-12-25T01:00:00Z" };
      return [200, decided ? { ...seen, report: { ...report, decision } } : seen];
    },
  );
  await userEvent.click(await screen.findByRole("button", { name: "조치함" }));
  await userEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "조치함" }));
  await waitFor(() => expect(row("결정").getByText("문제 없음")).toBeTruthy());
});

it("says who may read reports to someone who may not", async () => {
  show((client) => <TalkReportListPage client={client} />, () => [403, { error: "" }]);
  expect(await screen.findByText(/볼 권한이 없습니다/)).toBeTruthy();
});
