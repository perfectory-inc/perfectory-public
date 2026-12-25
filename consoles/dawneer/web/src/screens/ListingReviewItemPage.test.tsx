// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import type { DawneerClient } from "../api/client";
import { ListingReviewItemPage } from "./ListingReviewItemPage";

afterEach(cleanup);
// The papers' own card is not what is tried here.
vi.mock("./DocumentCard", () => ({ DocumentCard: () => null }));

const paper = (document_id: string, kind: string, ...fields: [string, string][]) => ({
  document_id,
  kind,
  fields: fields.map(([field, text]) => ({ field, text })),
});

it("publishes a direct listing with how each owner of its deed agreed, and why when they are not those read", async () => {
  const listing = {
    listing_id: "l1",
    version: 3,
    visibility: "public",
    transaction_method: "direct",
    category: "land",
    parcels: [],
    spaces: [],
    deal_type: "sale",
    updated_at: "2099-07-02T00:00:00Z",
  };
  const waiting = {
    listing: { listing, address: null, state: { publication: "unpublished", revision: "in_review" } },
    fingerprint: "seen",
    reports: [],
    removals: [],
    actions: [
      { action: "approve", refused: null },
      { action: "reject", refused: null },
    ],
  };
  const decideListingCase = vi.fn().mockResolvedValue({ ...waiting, actions: [] });
  const client = {
    staffListingCase: async () => waiting,
    staffListingOwnership: async () => [
      paper("deed", "title_deed", ["owner", "합성일"], ["owner", "합성이"]),
      paper("power", "power_of_attorney", ["principal", "합성이"]),
      paper("seal", "seal_certificate", ["name", "합성이"]),
    ],
    decideListingCase,
  };
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <ListingReviewItemPage client={client as unknown as DawneerClient} listingId="l1" />
      </QueryClientProvider>
    </I18nProvider>,
  );
  const publish = await screen.findByRole("button", { name: "공개" });
  expect(publish).toHaveProperty("disabled", true);
  await userEvent.click(screen.getByRole("button", { name: "등기부 보기" }));
  await screen.findByRole("button", { name: "등기부 다시 보기" });
  await userEvent.click(publish);
  const dialog = within(screen.getByRole("alertdialog"));
  const press = () => userEvent.click(dialog.getByRole("button", { name: "공개" }));
  const pick = async (owner: string, option: RegExp) => {
    await userEvent.click(dialog.getByRole("button", { name: new RegExp(owner) }));
    await userEvent.click(screen.getByRole("option", { name: option }));
  };
  await pick("소유자 1 고르세요|고르세요 소유자 1", /매물을 낸 본인/);
  await press();
  expect(decideListingCase).not.toHaveBeenCalled();
  await userEvent.click(dialog.getByRole("button", { name: "소유자 2 빼기" }));
  await press();
  expect(decideListingCase).not.toHaveBeenCalled();
  await userEvent.click(dialog.getByRole("button", { name: "소유자 더하기" }));
  await pick("소유자 2 고르세요|고르세요 소유자 2", /위임장 1 \(합성이\)/);
  await press();
  expect(decideListingCase).toHaveBeenCalledExactlyOnceWith("l1", {
    fingerprint: "seen",
    decision: {
      action: "approve",
      owners: ["self", { power_of_attorney: "power", seal_certificate: "seal" }],
      correction: null,
    },
  });
  expect((await screen.findByRole("status")).textContent).toBe("공개했습니다.");
});

it("sending one back says what to mend", async () => {
  const listing = {
    listing_id: "l1",
    visibility: "public",
    transaction_method: "brokerage",
    category: "land",
    parcels: [],
    spaces: [],
    deal_type: "sale",
    updated_at: "2099-07-02T00:00:00Z",
  };
  const waiting = {
    listing: { listing, address: null },
    fingerprint: "seen",
    reports: [],
    removals: [],
    actions: [
      { action: "approve", refused: null },
      { action: "reject", refused: null },
    ],
  };
  const decideListingCase = vi.fn().mockResolvedValue({ ...waiting, actions: [] });
  const client = { staffListingCase: async () => waiting, decideListingCase };
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <ListingReviewItemPage client={client as unknown as DawneerClient} listingId="l1" />
      </QueryClientProvider>
    </I18nProvider>,
  );
  await userEvent.click(await screen.findByRole("button", { name: "돌려보내기" }));
  const dialog = within(screen.getByRole("alertdialog"));
  for (const place of ["사진", "가격", "가격"]) await userEvent.click(dialog.getByRole("checkbox", { name: place }));
  await userEvent.type(dialog.getByRole("textbox", { name: "돌려보내는 이유 (매도자에게 그대로 보여요)" }), "다른 땅의 사진입니다");
  await userEvent.type(dialog.getByRole("textbox", { name: "메모 (직원끼리만 봐요)" }), "지도와 견줌");
  await userEvent.click(dialog.getByRole("button", { name: "돌려보내기" }));
  expect(decideListingCase).toHaveBeenCalledExactlyOnceWith("l1", {
    fingerprint: "seen",
    decision: { action: "reject", reason: "다른 땅의 사진입니다", to_mend: ["photos"] },
    note: "지도와 견줌",
  });
});
