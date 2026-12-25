// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";

import type { DawneerClient, TermsDraft } from "../api/client";
import { TermsPage } from "./TermsPage";

afterEach(cleanup);

const draft = (n: number, deal_requests: number): TermsDraft => ({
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
    body: "",
    recipients: [],
    refusal_right: "",
    refusal_consequence: "",
  },
  written_by: "1",
  written_at: "2026-12-25T01:00:00Z",
  decided_by: null,
  decided_at: null,
  decision: null,
});

it("says before approving how many requests the draft stops, when it stops any", async () => {
  const client = { termsVersions: async () => [], termsDrafts: async () => [draft(1, 3), draft(2, 0)], staffNames: async () => [] };
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <TermsPage client={client as unknown as DawneerClient} me="1" />
      </QueryClientProvider>
    </I18nProvider>,
  );
  const user = userEvent.setup({ delay: null });
  const ask = async (title: string) => {
    const row = (await screen.findByText(title)).closest("tr") as HTMLElement;
    await user.click(within(row).getByRole("button", { name: "승인" }));
    return within(screen.getByRole("alertdialog"));
  };
  const stops = await ask("보기 1");
  expect(stops.getByText(/진행 중인 의뢰 3건이 멈춥니다/)).toBeTruthy();
  await user.click(stops.getByRole("button", { name: "취소" }));
  expect((await ask("보기 2")).queryByText(/멈춥니다/)).toBeNull();
});
