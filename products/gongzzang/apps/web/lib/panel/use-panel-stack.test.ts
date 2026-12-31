// apps/web/lib/panel/use-panel-stack.test.ts
import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mockSearchParams = new URLSearchParams();

vi.mock("next/navigation", () => ({
  usePathname: () => window.location.pathname,
  useSearchParams: () => mockSearchParams,
}));

import { usePanelStack } from "./use-panel-stack";

const TEST_LISTING_ID = "0193b1e2-7c4a-7d3e-8f21-9a0b1c2d3e4f";

const went = vi.spyOn(window.history, "pushState");
const replaced = vi.spyOn(window.history, "replaceState");
const address = () => `${window.location.pathname}${window.location.search}`;

beforeEach(() => {
  window.history.replaceState(null, "", "/listings?sort=price_asc");
  went.mockClear();
  replaced.mockClear();
  mockSearchParams.delete("p");
});

describe("usePanelStack", () => {
  it("returns empty stack when ?p missing", () => {
    const { result } = renderHook(() => usePanelStack());
    expect(result.current.stack.entries).toHaveLength(0);
  });

  it("hydrates stack from ?p search param", () => {
    mockSearchParams.set("p", "parcel:9999900501107370000.summary");
    const { result } = renderHook(() => usePanelStack());
    expect(result.current.stack.entries).toHaveLength(1);
    expect(result.current.stack.entries[0]).toEqual({
      kind: "parcel",
      id: "9999900501107370000",
      view: "summary",
    });
  });

  it("push adds a step to the history and keeps the rest of the address", () => {
    const { result } = renderHook(() => usePanelStack());
    act(() => {
      result.current.push({ kind: "parcel", id: "9999900501107370000", view: "summary" });
    });
    expect(went).toHaveBeenCalledOnce();
    expect(address()).toBe("/listings?sort=price_asc&p=parcel%3A9999900501107370000.summary");
  });

  it("open makes what stood there give way, and the same one again is no step", () => {
    mockSearchParams.set(
      "p",
      `parcel:9999900501107370000.summary>listing:${TEST_LISTING_ID}.summary`,
    );
    const { result, rerender } = renderHook(() => usePanelStack());
    const parcel = { kind: "parcel", id: "9999900501107370001", view: "summary" } as const;
    act(() => result.current.open(parcel));
    expect(address()).toBe("/listings?sort=price_asc&p=parcel%3A9999900501107370001.summary");
    mockSearchParams.set("p", "parcel:9999900501107370001.summary");
    rerender();
    act(() => result.current.open(parcel));
    expect(went).toHaveBeenCalledOnce();
  });

  it("pop goes back one panel in place, and the last one leaves no ?p", () => {
    mockSearchParams.set(
      "p",
      `parcel:9999900501107370000.summary>listing:${TEST_LISTING_ID}.summary`,
    );
    const { result, rerender } = renderHook(() => usePanelStack());
    act(() => result.current.pop());
    expect(address()).toBe("/listings?sort=price_asc&p=parcel%3A9999900501107370000.summary");
    mockSearchParams.set("p", "parcel:9999900501107370000.summary");
    rerender();
    act(() => result.current.pop());
    expect(address()).toBe("/listings?sort=price_asc");
    expect(went).not.toHaveBeenCalled();
  });

  it("a listing opened alone goes to its own address, and closing it back to the map's", () => {
    const { result, rerender } = renderHook(() => usePanelStack());
    const listing = { kind: "listing", id: TEST_LISTING_ID, view: "summary" } as const;
    act(() => result.current.open(listing));
    expect(went).toHaveBeenCalledOnce();
    expect(address()).toBe(`/listings/${TEST_LISTING_ID}?sort=price_asc`);
    rerender();
    expect(result.current.stack.entries).toEqual([listing]);
    act(() => result.current.pop());
    expect(address()).toBe("/listings?sort=price_asc");
  });

  it("rename calls the parcel by its new name in every panel of it, in place", () => {
    const [ended, today] = [
      "1a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d",
      "2a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d",
    ];
    const other = "parcel:9999900501107370001.summary";
    const at = (name: string) =>
      `parcel:${name}.trades>${other}>building:${name}-loose.summary>sale:${name}-court-1-2.summary`;
    mockSearchParams.set("p", at(ended));
    const { result } = renderHook(() => usePanelStack());
    act(() => result.current.rename(ended, today));
    expect(new URLSearchParams(window.location.search).get("p")).toBe(at(today));
    expect(went).not.toHaveBeenCalled();
  });

  it("silent recover from broken url (empty stack)", () => {
    mockSearchParams.set("p", "invalid:bad.thing");
    const { result } = renderHook(() => usePanelStack());
    expect(result.current.stack.entries).toHaveLength(0);
    // depth-0 = silent recover
  });

  it("refuses push when depth would exceed PANEL_DEPTH_MAX", () => {
    // Hydrate with depth=8 (max).
    const long = Array.from({ length: 8 }, () => "parcel:9999900501107370000.summary").join(">");
    mockSearchParams.set("p", long);
    const { result } = renderHook(() => usePanelStack());
    expect(result.current.stack.entries).toHaveLength(8);

    act(() => {
      result.current.push({
        kind: "parcel",
        id: "9999900501107370001",
        view: "summary",
      });
    });
    expect(went).not.toHaveBeenCalled();
    expect(replaced).not.toHaveBeenCalled();
  });
});
