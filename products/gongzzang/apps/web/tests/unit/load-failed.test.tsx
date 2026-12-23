import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { describe, expect, it, vi } from "vitest";
import { ReadsFailed } from "@/components/load-failed";
import { NotificationBell } from "@/components/notifications/notification-bell";
import koMessages from "@/lib/i18n/ko.json";
import { fetchUnreadCount } from "@/lib/notifications/api";

vi.mock("@/lib/notifications/api", () => ({ fetchUnreadCount: vi.fn() }));

const renderScreen = (ui: React.ReactNode) =>
  render(
    <NextIntlClientProvider locale="ko" messages={koMessages}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        {ui}
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );

describe("a read that failed is said, not shown as nothing", () => {
  it("says what and why, and asks again on 다시 시도", async () => {
    const read = vi.fn().mockRejectedValueOnce(new TypeError("fetch failed")).mockResolvedValue(3);
    function Screen() {
      const query = useQuery({ queryKey: ["read"], queryFn: read });
      return (
        <>
          <ReadsFailed what="초대 링크를 불러오지 못했어요" reads={[query]} />
          {query.data}
        </>
      );
    }
    renderScreen(<Screen />);
    expect((await screen.findByRole("alert")).textContent).toContain(
      "네트워크 연결을 확인해 주세요",
    );
    fireEvent.click(screen.getByRole("button", { name: "다시 시도" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByText("3")).toBeTruthy();
  });

  it("does not show the alarm count as 0", async () => {
    vi.mocked(fetchUnreadCount).mockRejectedValue(new Error("503"));
    renderScreen(<NotificationBell />);
    expect(
      (await screen.findByRole("link", { name: "알림 수를 불러오지 못했어요" })).textContent,
    ).toBe("!");
  });
});
