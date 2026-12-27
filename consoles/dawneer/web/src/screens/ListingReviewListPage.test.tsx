// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";

import type { DawneerClient } from "../api/client";
import { ListingReviewListPage } from "./ListingReviewListPage";

afterEach(cleanup);

const row = (listing_id: string, land_ended: object | null, revision: string) => ({
  listing: { listing_id, category: "land", deal_type: "sale", parcels: [], updated_at: "2026-12-20T00:00:00Z" },
  address: `합성시 ${listing_id}`,
  state: { publication: "published", hidden: null, closed_reason: null, revision },
  land_ended,
});

it("shows the listings whose parcel is gone, from the first page, and which are being mended", async () => {
  const gone = [
    row("하나", { at: "2026-12-27T00:00:00Z", pnus: ["9999900000100010001"] }, "none"),
    row("둘", null, "in_review"),
    row("넷", null, "draft"),
  ];
  const staffListings = vi.fn(async ({ view }: { view?: string }) =>
    view ? { items: gone, next_page_token: null } : { items: [row("셋", null, "in_review")], next_page_token: "next" },
  );
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <ListingReviewListPage client={{ staffListings } as unknown as DawneerClient} />
      </QueryClientProvider>
    </I18nProvider>,
  );
  const user = userEvent.setup({ delay: null });
  await user.click(await screen.findByRole("button", { name: /다음/ }));
  expect(staffListings).toHaveBeenLastCalledWith({ view: undefined, page_token: "next" });

  await user.click(screen.getByRole("button", { name: /볼 매물/ }));
  await user.click(screen.getByRole("option", { name: "지번이 없어진 매물" }));
  expect(staffListings).toHaveBeenLastCalledWith({ view: "land_ended", page_token: undefined });
  await screen.findByText("합성시 하나");
  const [, first, second, third] = screen.getAllByRole("row").map(({ textContent }) => textContent);
  expect(first).toContain("공개 중1-1");
  expect(second).toContain("공개 중 · 검토 대기");
  expect(second).toContain("땅을 고쳐 검토 대기");
  expect(third).toContain("땅을 고치는 중");
});
