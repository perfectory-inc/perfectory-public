// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import type { ConsentTerms, DawneerClient, TermsDraftRow } from "../api/client";
import { TermsPage } from "./TermsPage";

afterEach(cleanup);

const draft = (n: number, deal_requests: number): TermsDraftRow => ({
  draft_id: `d${n}`,
  revision: 1,
  members: 10,
  deal_requests,
  version: {
    terms_id: `third-party-${n}`,
    kind: "third_party",
    title: `보기 ${n}`,
    effective_from: "2099-01-01",
    major: true,
  },
  written_by: "1",
  written_at: "2026-12-25T01:00:00Z",
  decided_by: null,
  decided_at: null,
  decision: null,
});

const whole = (version: TermsDraftRow["version"], body: string): ConsentTerms => ({
  ...version,
  body,
  recipients: [],
  refusal_right: "",
  refusal_consequence: "",
});

const show = (client: object) =>
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <TermsPage client={{ staffNames: async () => [], ...client } as unknown as DawneerClient} me="1" />
      </QueryClientProvider>
    </I18nProvider>,
  );
const rowOf = async (title: string) => within((await screen.findByText(title)).closest("tr") as HTMLElement);

it("says before approving how many requests the draft stops, when it stops any", async () => {
  const drafts = [draft(1, 3), draft(2, 0)];
  show({
    termsVersions: async () => [],
    termsDrafts: async () => drafts,
    termsDraft: async (id: string) => {
      const row = drafts.find(({ draft_id }) => draft_id === id) as TermsDraftRow;
      return { ...row, version: whole(row.version, "제1조") };
    },
  });
  const user = userEvent.setup({ delay: null });
  const ask = async (title: string) => {
    await user.click((await rowOf(title)).getByRole("button", { name: "승인" }));
    return within(await screen.findByRole("alertdialog"));
  };
  const stops = await ask("보기 1");
  expect(stops.getByText(/진행 중인 의뢰 3건이 멈춥니다/)).toBeTruthy();
  await user.click(stops.getByRole("button", { name: "취소" }));
  expect((await ask("보기 2")).queryByText(/멈춥니다/)).toBeNull();
});

it("reads a wording only when it is opened, and asks for an approval only over the wording it approves", async () => {
  const user = userEvent.setup({ delay: null });
  const row = draft(1, 0);
  const now = { ...row.version, terms_id: "third-party-0", title: "지금 판", effective_from: "2026-01-01" };
  const termsVersion = vi.fn(async () => whole(now, "제1조\n옛 조항"));
  // Revised after the list was read: what is shown is what is approved.
  const termsDraft = vi
    .fn()
    .mockRejectedValueOnce(new Error("503"))
    .mockResolvedValue({ ...row, revision: 2, version: whole(row.version, "제1조\n새 조항") });
  const decideTermsDraft = vi.fn().mockResolvedValue({});
  show({ termsVersions: async () => [now], termsDrafts: async () => [row], termsVersion, termsDraft, decideTermsDraft });
  await screen.findByText("지금 판");
  expect(termsVersion).not.toHaveBeenCalled();
  expect(termsDraft).not.toHaveBeenCalled();

  const approve = (await rowOf("보기 1")).getByRole("button", { name: "승인" });
  await user.click(approve);
  await screen.findByRole("alert");
  expect(screen.queryByRole("alertdialog")).toBeNull();

  await user.click(approve);
  const dialog = within(await screen.findByRole("alertdialog"));
  expect(dialog.getByText(/− 옛 조항/)).toBeTruthy();
  expect(dialog.getByText(/\+ 새 조항/)).toBeTruthy();
  await user.click(dialog.getByRole("button", { name: "승인" }));
  expect(decideTermsDraft).toHaveBeenCalledExactlyOnceWith("d1", { revision: 2, decision: "approved" });

  await user.click(await screen.findByRole("button", { name: "지금 판" }));
  expect(await screen.findByText(/옛 조항/)).toBeTruthy();
  expect(termsVersion).toHaveBeenCalledTimes(1);
});
