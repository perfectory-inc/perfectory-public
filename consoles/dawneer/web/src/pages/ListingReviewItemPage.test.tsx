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
    status: "in_review",
    visibility: "public",
    transaction_method: "direct",
    category: "land",
    assets: [],
    deal_type: "sale",
    updated_at: "2099-07-02T00:00:00Z",
  };
  const publishListing = vi.fn().mockResolvedValue({ ...listing, status: "published" });
  const client = {
    reviewListing: async () => ({ listing }),
    staffListingOwnership: async () => [
      paper("deed", "title_deed", ["owner", "합성일"], ["owner", "합성이"]),
      paper("power", "power_of_attorney", ["principal", "합성이"]),
      paper("seal", "seal_certificate", ["name", "합성이"]),
    ],
    publishListing,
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
  expect(publishListing).not.toHaveBeenCalled();
  await userEvent.click(dialog.getByRole("button", { name: "소유자 2 빼기" }));
  await press();
  expect(publishListing).not.toHaveBeenCalled();
  await userEvent.click(dialog.getByRole("button", { name: "소유자 더하기" }));
  await pick("소유자 2 고르세요|고르세요 소유자 2", /위임장 1 \(합성이\)/);
  await press();
  expect(publishListing).toHaveBeenCalledExactlyOnceWith("l1", 3, {
    owners: ["self", { power_of_attorney: "power", seal_certificate: "seal" }],
  });
  expect((await screen.findByRole("status")).textContent).toBe("공개했습니다.");
});
