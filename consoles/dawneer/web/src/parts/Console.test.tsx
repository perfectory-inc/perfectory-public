// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

import type { SessionInfo } from "../api/client";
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
  roles: ["DealAgent"],
  csrf: "c",
  gongzzang: "https://site.example.test",
  ends_in_seconds: 600,
};
const Home = () => <p>첫 메뉴 {useConsole().home ?? "모름"}</p>;

it("opens the screen before it knows the menus, and the menus as they are answered", async () => {
  let answer = (_: Response) => {};
  vi.stubGlobal("fetch", (path: string) =>
    path.includes("policy") ? new Promise<Response>((done) => (answer = chain(answer, done))) : Promise.resolve(Response.json(ME)),
  );
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <Console first={ME}>
          <Home />
        </Console>
      </QueryClientProvider>
    </I18nProvider>,
  );
  expect(screen.getByText("첫 메뉴 모름")).toBeTruthy();
  expect(screen.queryByRole("link", { name: "의뢰" })).toBeNull();

  answer(Response.json({}, { status: 403 }));
  expect(await screen.findByText("첫 메뉴 /deals")).toBeTruthy();
  expect(screen.getByRole("link", { name: "의뢰" })).toBeTruthy();
});

const chain = (before: (each: Response) => void, next: (each: Response) => void) => (each: Response) => {
  before(each);
  next(each.clone());
};
