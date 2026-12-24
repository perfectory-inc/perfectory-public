/**
 * A member takes a listing down whatever its newest version waits for, in the words of what that does: a public one is
 * closed, one in review has its review called off, a draft or a rejection never published is given up.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import ky from "ky";
import { NextIntlClientProvider } from "next-intl";
import { beforeEach, describe, expect, it, vi } from "vitest";

const act = vi.fn();
const upload = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    listingAct: { postJson: (...args: unknown[]) => act(...args) },
  },
}));
vi.mock("@/lib/members/organizations", async (original) => ({
  ...(await original<object>()),
  uploadDocument: () => upload(),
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
  submitting = false,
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
        <ListingActions listing={listing} submitting={submitting} />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

it("a listing a report took down says why it does not come back", async () => {
  const refused = async () =>
    Response.json({ detail: "in English", reason: "taken_down" }, { status: 403 });
  act.mockImplementation(() => ky.post("https://gongzzang.invalid", { fetch: refused }));
  show("draft", null, "brokerage");
  fireEvent.click(screen.getByRole("button", { name: "바로 올리기" }));
  await waitFor(() =>
    expect(toastError).toHaveBeenCalledWith("신고를 확인해 내린 매물이라 다시 올릴 수 없어요"),
  );
});

it("a direct listing just saved asks for its deed, and can be left for later", () => {
  show("draft", null, "direct", true);
  const dialog = screen.getByRole("dialog", { name: "소유 확인 서류를 올려 주세요" });
  fireEvent.click(within(dialog).getByText("나중에", { selector: "button" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(act).not.toHaveBeenCalled();
});

it("a deed sent before the member service knows the listing is sent again", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const refused = async () =>
    Response.json({ code: "listing", detail: "내 매물이 아닙니다." }, { status: 422 });
  upload.mockImplementationOnce(() =>
    ky.post("https://gongzzang.invalid", { fetch: refused, retry: 0 }).json(),
  );
  upload.mockResolvedValue({ document_id: "d" });
  show("draft", null, "direct", true);
  const deed = new File(["%PDF"], "deed.pdf", { type: "application/pdf" });
  const input = document.querySelector('input[type="file"]') as HTMLInputElement;
  fireEvent.change(input, { target: { files: [deed] } });
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(1));
  await vi.advanceTimersByTimeAsync(2_500);
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(2));
  const send = within(screen.getByRole("dialog")).getByRole("button", { name: "검토 요청" });
  await waitFor(() => expect(send).toHaveProperty("disabled", false));
  expect(screen.queryByRole("alert")).toBeNull();
  vi.useRealTimers();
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
    ["in_review", null, "검토 거두기"],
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
