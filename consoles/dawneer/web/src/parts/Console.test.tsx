// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

import type { Operation } from "@perfectory/platform/relay-staff";
import type { SessionInfo } from "../api/session";
import { Console, useConsole } from "./Console";

vi.mock("next/navigation", () => ({ usePathname: () => "/complexes" }));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const ME: SessionInfo = {
  sub: "1",
  name: "한보기",
  email: "s@example.test",
  can: ["staffDealRequests"],
  csrf: "c",
  gongzzang: "https://site.example.test",
  photos: "https://api.example.test",
  ends_in_seconds: 600,
};
const Home = () => <p>첫 메뉴 {useConsole().home}</p>;

const open = (can: Operation[] = ME.can) => {
  cleanup();
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <Console first={{ ...ME, can }}>
          <Home />
        </Console>
      </QueryClientProvider>
    </I18nProvider>,
  );
};

it("shows the menus the person may open and asks for nothing itself", () => {
  const asked = vi.fn();
  vi.stubGlobal("fetch", asked);
  open();
  expect(screen.getByText("첫 메뉴 /deals")).toBeTruthy();
  expect(screen.getByRole("link", { name: "산업단지" })).toBeTruthy();
  expect(screen.queryByRole("link", { name: "데이터 흐름" })).toBeNull();
  open(["dataStatus", "list_items"]);
  expect(screen.getByText("첫 메뉴 /lineage")).toBeTruthy();
  expect(screen.getByRole("link", { name: "데이터 흐름" })).toBeTruthy();
  expect(asked).not.toHaveBeenCalled();
});
