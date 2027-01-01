// @vitest-environment happy-dom
import type { ConsentTerms, TermsDraftRow } from "@perfectory/platform/member";
import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import { type Asked, id, refused, serves, shows } from "../testing/serves";
import { TermsPage } from "./TermsPage";

const draft = (n: number, deal_requests: number): TermsDraftRow => ({
  draft_id: id(n),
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

const rowOf = async (title: string) => within((await screen.findByText(title)).closest("tr") as HTMLElement);

it("says before approving how many requests the draft stops, when it stops any", async () => {
  const drafts = [draft(1, 3), draft(2, 0)];
  serves({
    consentTermsVersions: () => [],
    termsDrafts: () => drafts,
    termsDraft: ({ path }: Asked) => {
      const row = drafts.find(({ draft_id }) => draft_id === path?.draft_id) as TermsDraftRow;
      return { ...row, version: whole(row.version, "제1조") };
    },
  });
  shows(<TermsPage me="1" />);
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
  const consentTermsVersion = vi.fn(() => whole(now, "제1조\n옛 조항"));
  // Revised after the list was read: what is shown is what is approved.
  const termsDraft = vi
    .fn()
    .mockRejectedValueOnce(refused(503))
    .mockResolvedValue({ ...row, revision: 2, version: whole(row.version, "제1조\n새 조항") });
  const decideTermsDraft = vi.fn().mockResolvedValue({});
  serves({ consentTermsVersions: () => [now], termsDrafts: () => [row], consentTermsVersion, termsDraft, decideTermsDraft });
  shows(<TermsPage me="1" />);
  await screen.findByText("지금 판");
  expect(consentTermsVersion).not.toHaveBeenCalled();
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
  expect(decideTermsDraft).toHaveBeenCalledExactlyOnceWith({ path: { draft_id: id(1) }, body: { revision: 2, decision: "approved" } });

  await user.click(await screen.findByRole("button", { name: "지금 판" }));
  expect(await screen.findByText(/옛 조항/)).toBeTruthy();
  expect(consentTermsVersion).toHaveBeenCalledTimes(1);
});
