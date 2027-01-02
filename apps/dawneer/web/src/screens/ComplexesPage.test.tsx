// @vitest-environment happy-dom
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

import type { DawneerClient } from "../api/client";
import { ComplexesPage } from "./ComplexesPage";

afterEach(cleanup);

const complexes = Array.from({ length: 51 }, (_, at) => ({
  complex_id: `c${at}`,
  official_complex_code: String(999000 + at),
  name: `합성단지 ${String(at).padStart(2, "0")}`,
  kind: "national",
  status: "operating",
  sido_code: "99",
  sido_name: "합성시",
  development_stage: "preparing",
  official_area_sqm: "3305.50",
  profile_object_key: `serving/industrial_complex/profile/${at}.json`,
  content_sha256: "0",
}));

const show = (complexId: string | null) => {
  const client = {
    complexes: vi.fn(async () => complexes),
    complexProfile: vi.fn(async () => ({ ...complexes[7], kind_raw: "국가산업단지", published_at_utc: "2099-01-01T00:00:00Z" })),
  };
  render(
    <I18nProvider locale="ko-KR">
      <QueryClientProvider client={new QueryClient()}>
        <ComplexesPage client={client as unknown as DawneerClient} complexId={complexId} />
      </QueryClientProvider>
    </I18nProvider>,
  );
  return client;
};

it("turns the pages of a list it read once", async () => {
  const client = show(null);
  expect(await screen.findByRole("link", { name: "합성단지 00" })).toBeTruthy();
  expect(screen.getByText(/모두 51개 가운데 1–50/)).toBeTruthy();
  screen.getByRole("button", { name: "다음 쪽" }).click();
  expect(await screen.findByRole("link", { name: "합성단지 50" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "다음 쪽" })).toBeNull();
  expect(client.complexes).toHaveBeenCalledTimes(1);
  expect(client.complexProfile).not.toHaveBeenCalled();
});

it("opens one by the document its line names", async () => {
  const client = show("c7");
  expect(await screen.findByText("국가산업단지")).toBeTruthy();
  expect(client.complexProfile).toHaveBeenCalledExactlyOnceWith("serving/industrial_complex/profile/7.json");
});

it("says so when no complex has the address's id", async () => {
  const client = show("nowhere");
  expect(await screen.findByText("없는 산업단지입니다")).toBeTruthy();
  expect(client.complexProfile).not.toHaveBeenCalled();
});
