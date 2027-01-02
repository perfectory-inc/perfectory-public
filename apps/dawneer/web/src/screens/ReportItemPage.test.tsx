// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import type { DawneerClient, ListingCase } from "../api/client";
import { ListingReviewItemPage } from "./ListingReviewItemPage";
import { ReportItemPage } from "./ReportItemPage";

afterEach(cleanup);

const report = (report_id: string, decision: string, restrict_until: string | null, undone: object | null = null) => ({
  report_id,
  listing_id: "l1",
  listing_version: 1,
  reporter_member_id: "m1",
  owner_member_id: "m2",
  organization_id: null,
  reason: "other",
  memo: null,
  reported_at: "2099-07-01T00:00:00Z",
  reports_of_listing: 3,
  decision: { decision, note: "합성 메모", restrict_until, decided_by: "s1", decided_at: "2099-07-01T00:00:00Z", undone },
});
const removed = { by_report: true, reason: null, report_reason: "other", removed_at: "2099-07-02T00:00:00Z" };
const listing = {
  listing_id: "l1",
  version: 2,
  visibility: "public",
  transaction_method: "brokerage",
  category: "land",
  parcels: [],
  spaces: [],
  deal_type: "sale",
  updated_at: "2099-07-02T00:00:00Z",
};
const down = {
  listing: { listing, address: null, state: { publication: "closed", revision: "none", closed_reason: "reported", hidden: null, removed } },
  // Another listing's report restricts them for longer.
  facts: { restricted_until: "2099-09-09T00:00:00Z", restrictions: [] },
  left_out: [],
  fingerprint: "seen",
  reports: [
    report("r1", "take_down", null),
    report("r2", "restrict", "2099-08-01T00:00:00Z"),
    report("r3", "restrict", "2099-08-01T00:00:00Z", { reason: "합성 까닭", undone_by: "s1", undone_at: "2099-07-03T00:00:00Z" }),
  ],
  removals: [
    {
      by_report: false,
      reason: "합성: 같은 매물이 둘",
      report_reason: null,
      note: "합성: 지도와 견줌",
      removed_by: "s1",
      removed_at: "2099-06-01T00:00:00Z",
      undone: { reason: "합성: 다른 땅이었음", undone_by: "s1", undone_at: "2099-06-02T00:00:00Z" },
    },
    { ...removed, note: null, removed_by: null, undone: null },
  ],
  actions: [
    { action: "restore", refused: null },
    { action: "lift_restriction", refused: null },
  ],
} as unknown as ListingCase;

function show(page: (client: DawneerClient) => React.ReactNode, seen = down) {
  const decideListingCase = vi.fn().mockResolvedValue({ ...down, actions: [] });
  const client = { staffListingCase: async () => seen, staffNames: async () => [], decideListingCase };
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>{page(client as unknown as DawneerClient)}</QueryClientProvider>
    </I18nProvider>,
  );
  return decideListingCase;
}

async function press(open: string, confirm: string) {
  await userEvent.click(await screen.findByRole("button", { name: open }));
  const dialog = within(screen.getByRole("alertdialog"));
  await userEvent.click(dialog.getByRole("button", { name: confirm }));
  await userEvent.type(dialog.getByRole("textbox"), "잘못 봤습니다");
  await userEvent.click(dialog.getByRole("button", { name: confirm }));
}

it("brings back what staff took down, with why, from the listing's own page", async () => {
  const decide = show((client) => <ListingReviewItemPage client={client} listingId="l1" photos="https://api.example.test" />);
  await userEvent.click(await screen.findByRole("button", { name: "내린 매물 되돌리기" }));
  const dialog = within(screen.getByRole("alertdialog"));
  // Of its three reports one restricts still: one took it down, one was taken back.
  expect(dialog.getAllByText(/^기타 신고: 2099. 8. 1/)).toHaveLength(1);
  expect(dialog.getByText(/올리기 제한 1개도/)).toBeTruthy();
  await userEvent.click(dialog.getByRole("button", { name: "취소" }));
  await press("내린 매물 되돌리기", "되돌리기");
  // Once: the first press had no reason yet.
  expect(decide).toHaveBeenCalledExactlyOnceWith("l1", {
    fingerprint: "seen",
    decision: { action: "restore", reason: "잘못 봤습니다" },
  });
  expect((await screen.findByRole("status")).textContent).toContain("되돌렸습니다");
  expect(screen.getAllByText("신고: 기타").length).toBeGreaterThan(0);
  expect(screen.getByText(/올리기 제한 \(거둠\)/)).toBeTruthy();
});

it("takes a listing that is out down with why, which its lister reads, and offers that on no other", async () => {
  const out = { ...down, listing: { ...down.listing, state: { ...down.listing?.state, publication: "published", closed_reason: null, removed: null } }, actions: [{ action: "close", refused: null }] };
  const decide = show((client) => <ListingReviewItemPage client={client} listingId="l1" photos="https://api.example.test" />, out as ListingCase);
  await userEvent.click(await screen.findByRole("button", { name: "매물 내리기" }));
  const dialog = within(screen.getByRole("alertdialog"));
  await userEvent.type(dialog.getByRole("textbox", { name: "내리는 이유 (매도자에게 그대로 보여요)" }), "같은 매물이 둘입니다");
  await userEvent.click(dialog.getByRole("button", { name: "매물 내리기" }));
  expect(decide).toHaveBeenCalledExactlyOnceWith("l1", { fingerprint: "seen", decision: { action: "close", reason: "같은 매물이 둘입니다" } });
  cleanup();
  show((client) => <ListingReviewItemPage client={client} listingId="l1" photos="https://api.example.test" />);
  await screen.findByRole("button", { name: "내린 매물 되돌리기" });
  expect(screen.queryByRole("button", { name: "매물 내리기" })).toBeNull();
});

it("lifts the restriction of the report that holds one, and offers it on no other", async () => {
  const decide = show((client) => <ReportItemPage client={client} listingId="l1" reportId="r2" />);
  await userEvent.click(await screen.findByRole("button", { name: "올리기 제한 풀기" }));
  const dialog = within(screen.getByRole("alertdialog"));
  expect(dialog.getByText(/2099. 8. 1/)).toBeTruthy();
  await userEvent.click(dialog.getByRole("button", { name: "취소" }));
  await press("올리기 제한 풀기", "풀기");
  expect(decide).toHaveBeenCalledExactlyOnceWith("l1", {
    fingerprint: "seen",
    decision: { action: "lift_restriction", report_id: "r2", reason: "잘못 봤습니다" },
  });
  for (const other of ["r1", "r3"]) {
    cleanup();
    show((client) => <ReportItemPage client={client} listingId="l1" reportId={other} />);
    await screen.findByRole("button", { name: "내린 매물 되돌리기" });
    expect(screen.queryByRole("button", { name: "올리기 제한 풀기" })).toBeNull();
  }
  // Why it was down before, and why it came back, stand beside the report that asks again.
  for (const said of ["합성: 같은 매물이 둘", "합성: 지도와 견줌", "합성: 다른 땅이었음"])
    expect(screen.getByText(said)).toBeTruthy();
  expect(screen.getByText("합성 까닭")).toBeTruthy();
});

it("restricts for what staff found: what was reported until they change it, and never for nothing", async () => {
  const waits = { ...report("r4", "restrict", null), decision: null };
  const decide = show((client) => <ReportItemPage client={client} listingId="l1" reportId="r4" />, {
    ...down,
    reports: [waits],
  } as unknown as ListingCase);
  await userEvent.click(await screen.findByRole("button", { name: "올리기 제한" }));
  const dialog = within(screen.getByRole("alertdialog"));
  await userEvent.type(dialog.getByRole("textbox", { name: /직원끼리만/ }), "전화해 봄");
  // What was reported names nothing to put right: its lister is written why, or nothing is sent.
  const told = dialog.getByRole("textbox", { name: "회원에게 보일 이유" });
  await userEvent.type(told, "  ");
  await userEvent.click(dialog.getByRole("button", { name: "올리기 제한" }));
  expect(decide).not.toHaveBeenCalled();
  await userEvent.type(told, "사진이 다른 곳입니다");
  await userEvent.click(dialog.getByRole("checkbox", { name: "기타", checked: true }));
  expect(dialog.queryByRole("textbox", { name: "회원에게 보일 이유" })).toBeNull();
  await userEvent.click(dialog.getByRole("button", { name: "올리기 제한" }));
  expect(dialog.getByText("이유를 하나는 골라 주세요.")).toBeTruthy();
  expect(decide).not.toHaveBeenCalled();
  await userEvent.click(dialog.getByRole("checkbox", { name: "가격이 달라요" }));
  await userEvent.click(dialog.getByRole("checkbox", { name: "기타" }));
  await userEvent.click(dialog.getByRole("button", { name: "올리기 제한" }));
  expect(decide).toHaveBeenCalledExactlyOnceWith("l1", {
    fingerprint: "seen",
    note: "전화해 봄",
    decision: {
      action: "decide_report",
      report_id: "r4",
      decision: "restrict",
      days: 7,
      reasons: ["wrong_price", "other"],
      told: "사진이 다른 곳입니다",
    },
  });
});
