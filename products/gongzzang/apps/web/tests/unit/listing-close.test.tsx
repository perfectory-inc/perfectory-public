/**
 * A member takes back a change or closes what is out, each in the words of what it does: a review is called off, a change
 * beside a version that stays is thrown away, a listing never published is given up, one that is out ends for a reason.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import ky from "ky";
import { NextIntlClientProvider } from "next-intl";
import { beforeEach, describe, expect, it, vi } from "vitest";

const act = vi.fn();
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
import type { ListingState, MyListing } from "@/lib/listings/mutations";

const ID = "0192f0aa-0000-7000-8000-000000000001";
type Stands = readonly [ListingState["publication"], ListingState["revision"]];

function show(
  [publication, revision]: Stands,
  transaction_method = "direct",
  submitting = false,
): void {
  const of = {
    listing: { listing_id: ID, version: 3, transaction_method },
    state: { publication, revision },
  } as MyListing;
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NextIntlClientProvider locale="ko" messages={koMessages}>
        <ListingActions of={of} submitting={submitting} />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

it("a refused step says why in the platform's words", async () => {
  const detail = "신고를 확인해 내린 매물이라 다시 올릴 수 없어요";
  const refused = async () => Response.json({ detail, code: "taken_down" }, { status: 403 });
  act.mockImplementation(() => ky.post("https://gongzzang.invalid", { fetch: refused }));
  show(["unpublished", "draft"], "brokerage");
  fireEvent.click(screen.getByRole("button", { name: "바로 올리기" }));
  await waitFor(() => expect(toastError).toHaveBeenCalledWith(detail));
});

it("a direct listing just saved asks for its deed, and can be left for later", () => {
  show(["unpublished", "draft"], "direct", true);
  const dialog = screen.getByRole("dialog", { name: "소유 확인 서류를 올려 주세요" });
  fireEvent.click(within(dialog).getByText("나중에", { selector: "button" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(act).not.toHaveBeenCalled();
});

describe("taking a listing down", () => {
  beforeEach(() => {
    act.mockReset();
    act.mockResolvedValue({});
  });

  const headers = { "If-Match": '"3"' };

  it.each([
    [["published", "in_review"], "검토 거두기", "withdraw"],
    [["unpublished", "in_review"], "검토 거두기", "withdraw"],
    [["published", "draft"], "고친 내용 버리기", "discard"],
    [["published", "rejected"], "고친 내용 버리기", "discard"],
    [["closed", "draft"], "고친 내용 버리기", "discard"],
    [["unpublished", "rejected"], "지우기", "discard"],
    [["unpublished", "draft"], "지우기", "discard"],
  ] as const)("a change of one that stands %s says %s", async (stands, words, step) => {
    show(stands);

    fireEvent.click(screen.getByRole("button", { name: words }));
    expect(act).not.toHaveBeenCalled();
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: words }));

    await waitFor(() => expect(act).toHaveBeenCalledWith({ id: ID, step }, { headers }));
  });

  it.each(["none", "draft", "in_review", "rejected"] as const)(
    "one that is out is closed for a reason, its change %s",
    async (revision) => {
      show(["published", revision]);
      fireEvent.click(screen.getByRole("button", { name: "닫기" }));
      const dialog = within(screen.getByRole("dialog"));
      const close = dialog.getByRole("button", { name: "닫기" });
      expect(close).toHaveProperty("disabled", true);
      fireEvent.click(dialog.getByRole("radio", { name: "거래됐어요" }));
      fireEvent.click(close);
      await waitFor(() =>
        expect(act).toHaveBeenCalledWith(
          { id: ID, step: "close" },
          { headers, json: { reason: "sold" } },
        ),
      );
    },
  );

  it("leaves a draft its next step", () => {
    show(["unpublished", "draft"]);
    expect(screen.getByRole("button", { name: "검토 요청" })).toBeDefined();
    expect(screen.queryByRole("button", { name: "닫기" })).toBeNull();
  });

  it("offers nothing on a closed listing", () => {
    show(["closed", "none"]);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
