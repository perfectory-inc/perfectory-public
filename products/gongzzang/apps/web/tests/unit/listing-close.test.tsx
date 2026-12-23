/**
 * A member takes a listing down whatever its newest version waits for, in the words of what that does: a public one is
 * closed, one in review has its review called off, a draft or a rejection never published is given up.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { beforeEach, describe, expect, it, vi } from "vitest";

const act = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: { listingAct: { postJson: (...args: unknown[]) => act(...args) } },
}));

import { ListingActions } from "@/components/listings/listing-actions";
import koMessages from "@/lib/i18n/ko.json";
import type { Listing } from "@/lib/listings/platform";

const ID = "0192f0aa-0000-7000-8000-000000000001";
const PUBLISHED = "2026-01-02T00:00:00Z";

function show(status: Listing["status"], published_at: string | null): void {
  const listing = {
    listing_id: ID,
    version: 3,
    status,
    published_at,
    transaction_method: "direct",
  } as Listing;
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NextIntlClientProvider locale="ko" messages={koMessages}>
        <ListingActions listing={listing} />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

describe("closing a listing", () => {
  beforeEach(() => {
    act.mockReset();
    act.mockResolvedValue({});
  });

  it.each([
    ["published", PUBLISHED, "닫기"],
    ["paused", PUBLISHED, "닫기"],
    ["in_review", PUBLISHED, "닫기"],
    ["rejected", PUBLISHED, "닫기"],
    ["draft", PUBLISHED, "닫기"],
    ["in_review", null, "심사 거두기"],
    ["rejected", null, "지우기"],
    ["draft", null, "지우기"],
  ] as const)("of a listing %s (published %s) says %s", async (status, published, words) => {
    show(status, published);

    fireEvent.click(screen.getByRole("button", { name: words }));
    expect(act).not.toHaveBeenCalled();
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: words }));

    await waitFor(() =>
      expect(act).toHaveBeenCalledWith({ id: `${ID}:close` }, { headers: { "If-Match": '"3"' } }),
    );
  });

  it("leaves a draft its next step", () => {
    show("draft", null);
    expect(screen.getByRole("button", { name: "검토 요청" })).toBeDefined();
  });

  it("offers nothing on a closed listing", () => {
    show("closed", PUBLISHED);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
