/**
 * The map program is asked for by the map screen alone, and one that does not come says so beside a list that works.
 */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({ stack: { entries: [] }, push: vi.fn() }),
}));

import { ListingMap } from "@/components/listings/listing-map";
import koMessages from "@/lib/i18n/ko.json";
import { loadNaverMaps } from "@/lib/naver-maps";

const CLIENT = "synthetic";
let asked: HTMLScriptElement[];
const fail = () => act(async () => asked.at(-1)?.onerror?.(new Event("error")));

describe("the map program", () => {
  beforeEach(() => {
    asked = [];
    vi.spyOn(document.head, "append").mockImplementation((script) => {
      asked.push(script as HTMLScriptElement);
    });
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("that cannot be fetched is said on the map, and asked for again when the visitor asks", async () => {
    render(
      <QueryClientProvider client={new QueryClient()}>
        <NextIntlClientProvider locale="ko" messages={koMessages}>
          <ListingMap naverMapsClientId={CLIENT} />
        </NextIntlClientProvider>
      </QueryClientProvider>,
    );
    expect(asked).toHaveLength(1);
    await fail();
    expect(screen.getByRole("alert").textContent).toContain("지도를 불러오지 못했어요");

    fireEvent.click(screen.getByRole("button", { name: koMessages.queryState.again }));
    expect(asked).toHaveLength(2);
    expect(screen.queryByRole("alert")).toBeNull();
    await fail();
    expect(screen.getByRole("alert")).toBeDefined();
  });

  it("is fetched once, with its GL part, and is ready when it calls back", async () => {
    const program = { maps: {} };
    const [first, second] = [loadNaverMaps(CLIENT), loadNaverMaps(CLIENT)];
    expect(asked).toHaveLength(1);
    const query = new URL(asked[0]?.src ?? "").searchParams;
    expect(query.get("submodules")).toBe("gl");
    vi.stubGlobal("naver", program);
    (window as unknown as Record<string, () => void>)[query.get("callback") ?? ""]?.();
    expect(await first).toBe(program);
    expect(await second).toBe(program);
  });
});
