import { fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { beforeEach, describe, expect, it, vi } from "vitest";
import messages from "@/lib/i18n/ko.json";
import type { PanelStackEntry } from "@/lib/panel/types";

const parcel: PanelStackEntry = { kind: "parcel", id: "9999900501107370000", view: "summary" };
const listing: PanelStackEntry = {
  kind: "listing",
  id: "0193b1e2-7c4a-7d3e-8f21-9a0b1c2d3e4f",
  view: "summary",
};

let wide = true;
let entries: PanelStackEntry[] = [];
const pop = vi.fn();
vi.stubGlobal("matchMedia", () => ({
  matches: wide,
  addEventListener: () => {},
  removeEventListener: () => {},
}));
vi.mock("@/lib/panel/panel-entry-view", () => ({
  PanelEntryView: ({ entry }: { entry: PanelStackEntry }) => (
    <button type="button">{entry.id}</button>
  ),
}));
vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({ stack: { v: 1, entries }, pop, push: () => {}, truncate: () => {} }),
}));

import { PanelRenderer } from "@/lib/panel/panel-renderer";

const page = () => (
  <NextIntlClientProvider locale="ko" messages={messages}>
    <button type="button">지도</button>
    <PanelRenderer />
  </NextIntlClientProvider>
);

beforeEach(() => pop.mockReset());

describe("PanelRenderer", () => {
  it("wide: a named region beside a page that stays readable, with the last two entries", () => {
    wide = true;
    entries = [parcel, parcel, listing];
    render(page());
    const region = screen.getByRole("region", { name: "매물" });
    expect(region).toHaveFocus();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "지도" })).toBeVisible();
    expect(screen.getAllByText(parcel.id)).toHaveLength(1);
    expect(screen.getByText(listing.id)).toBeVisible();
  });

  it("wide: Escape closes it from inside, and is left alone outside or once something else took it", () => {
    wide = true;
    entries = [parcel];
    render(page());
    fireEvent.keyDown(screen.getByRole("button", { name: "지도" }), { key: "Escape" });
    const taken = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    taken.preventDefault();
    fireEvent(screen.getByText(parcel.id), taken);
    expect(pop).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByText(parcel.id), { key: "Escape" });
    expect(pop).toHaveBeenCalledTimes(1);
  });

  it("wide: the keyboard follows what it shows, and goes back to what opened it", () => {
    wide = true;
    entries = [];
    const { rerender } = render(page());
    screen.getByRole("button", { name: "지도" }).focus();
    entries = [parcel];
    rerender(page());
    screen.getByText(parcel.id).focus();
    entries = [parcel, listing];
    rerender(page());
    expect(screen.getByRole("region", { name: "매물" })).toHaveFocus();
    entries = [];
    rerender(page());
    expect(screen.getByRole("button", { name: "지도" })).toHaveFocus();
  });

  it("narrow: a dialog over the page with the last entry, its name as the title", async () => {
    wide = false;
    entries = [];
    const { rerender } = render(page());
    const opener = screen.getByRole("button", { name: "지도" });
    opener.focus();
    entries = [parcel, listing];
    rerender(page());
    expect(screen.getByRole("dialog", { name: "매물" })).toBeVisible();
    expect(screen.queryByText(parcel.id)).toBeNull();
    // The page behind is out of a screen reader's reach.
    expect(screen.queryByRole("button", { name: "지도" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "이전" }));
    expect(pop).toHaveBeenCalledTimes(1);
    entries = [];
    rerender(page());
    await vi.waitFor(() => expect(opener).toHaveFocus());
  });
});
