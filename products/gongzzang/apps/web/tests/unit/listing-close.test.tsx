/**
 * A member takes a listing down whatever its newest version waits for, in the words of what that does: a public one is
 * closed, one in review has its review called off, a draft or a rejection never published is given up.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { HTTPError } from "ky";
import { NextIntlClientProvider } from "next-intl";
import { beforeEach, describe, expect, it, vi } from "vitest";

const act = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: { listingAct: { postJson: (...args: unknown[]) => act(...args) } },
}));

const toastError = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: toastError } }));

import { ListingActions } from "@/components/listings/listing-actions";
import koMessages from "@/lib/i18n/ko.json";
import type { Listing } from "@/lib/listings/platform";

const ID = "0192f0aa-0000-7000-8000-000000000001";
const PUBLISHED = "2026-01-02T00:00:00Z";

function show(
  status: Listing["status"],
  published_at: string | null,
  transaction_method = "direct",
): void {
  const listing = {
    listing_id: ID,
    version: 3,
    status,
    published_at,
    transaction_method,
  } as Listing;
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NextIntlClientProvider locale="ko" messages={koMessages}>
        <ListingActions listing={listing} />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

it("a listing a report took down says why it does not come back", async () => {
  const response = Response.json({ detail: "in English", reason: "taken_down" }, { status: 403 });
  act.mockRejectedValue(new HTTPError(response, new Request("https://example.test"), {} as never));
  show("draft", null, "brokerage");
  fireEvent.click(screen.getByRole("button", { name: "바로 올리기" }));
  await waitFor(() =>
    expect(toastError).toHaveBeenCalledWith("신고를 확인해 내린 매물이라 다시 올릴 수 없어요"),
  );
});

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
