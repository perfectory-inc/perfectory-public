import { QueryState, type Read, ReadsFailed } from "@gongzzang/ui";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { HTTPError, type NormalizedOptions } from "ky";
import { NextIntlClientProvider } from "next-intl";
import { describe, expect, it, vi } from "vitest";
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

describe("a read's four states", () => {
  const read = (over: Partial<Read<string[]>>): Read<string[]> => ({
    data: undefined,
    error: null,
    isLoadingError: false,
    refetch: vi.fn(),
    ...over,
  });
  const show = (over: Partial<Read<string[]>>, empty: string | null = "알림이 없어요") =>
    renderScreen(
      <QueryState read={read(over)} failed="알림을 불러오지 못했어요" empty={empty}>
        {(names) => <p>받은 것 {names.join()}</p>}
      </QueryState>,
    );
  const answered = (status: number) =>
    new HTTPError(
      new Response("the office is suspended", { status, statusText: "Forbidden by policy" }),
      new Request("https://api.example.invalid/"),
      {} as NormalizedOptions,
    );

  it("says it is waiting", () => {
    show({});
    expect(screen.getByRole("status").textContent).toBe("불러오는 중이에요");
  });

  it("draws the answer, an empty one in its own words", () => {
    show({ data: ["하나"] });
    expect(screen.getByText("받은 것 하나")).toBeTruthy();
    show({ data: [] });
    expect(screen.getByText("알림이 없어요")).toBeTruthy();
  });

  it("leaves an empty answer to the screen that says it draws one", () => {
    show({ data: [] }, null);
    expect(screen.getByText("받은 것")).toBeTruthy();
  });

  it("keeps the server's words off the screen and offers another try", () => {
    const refetch = vi.fn();
    show({ isLoadingError: true, error: answered(500), refetch });
    expect(screen.getByRole("alert").textContent).not.toMatch(/[a-z]/i);
    fireEvent.click(screen.getByRole("button", { name: "다시 시도" }));
    expect(refetch).toHaveBeenCalledOnce();
  });

  it("offers no other try where the reader is not allowed", () => {
    show({ isLoadingError: true, error: answered(403) });
    expect(screen.getByRole("alert").textContent).toContain("이 내용을 볼 권한이 없어요");
    expect(screen.queryByRole("button")).toBeNull();
  });
});
