import { fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
// The door loads these two on its own. Here they are loaded first, so that no test waits for code.
import "@/features/parcel/fact-words";
import "@/lib/api/parcels";
import { KINDS } from "@/lib/panel/codec";
import type { PanelStackEntry } from "@/lib/panel/types";
import { OpenBoard } from "@/screens/find/open-board";
import { PANELS } from "@/screens/find/opened";
import { show } from "@/tests/show";

const COMPLEX: PanelStackEntry = {
  kind: "complex",
  id: "7df3859c-1e0a-51fa-8b7d-9a1c2e3f4a5b",
  view: "summary",
};
const PARCEL: PanelStackEntry = { kind: "parcel", id: "9999900000100120003", view: "summary" };

let entries: PanelStackEntry[] = [];
const [pop, truncate] = [vi.fn(), vi.fn()];
const asked = vi.fn(async (_address: string) => new Response(null, { status: 404 }));
vi.mock("next/navigation", () => ({ usePathname: () => "/listings" }));
vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({ stack: { v: 1, entries }, pop, truncate, push: () => {} }),
}));
vi.mock("@/screens/find/complex-panel", async () => {
  const { Panel } = await import("@perfectory/ui");
  const { usePanelWay } = await import("@/lib/panel/use-panel-way");
  return {
    default: function One({ id }: { id: string }) {
      return (
        <Panel title="단지" {...usePanelWay()}>
          {id}
        </Panel>
      );
    },
  };
});
vi.mock("@/screens/find/parcel-panel", () => ({
  default: () => {
    throw new Error("broken");
  },
}));

const board = (
  <OpenBoard behind="지도">
    <p>첫째 판</p>
  </OpenBoard>
);
beforeEach(() => {
  entries = [];
  vi.clearAllMocks();
  vi.stubGlobal("fetch", asked);
});

it("has a panel for every kind and view an address can name, and for nothing else", () => {
  const named = Object.entries(KINDS).flatMap(([kind, { views }]) =>
    [...views].map((view) => `${kind}.${view}`),
  );
  expect(Object.keys(PANELS).sort()).toEqual(named.sort());
});

it("shows the last one opened, beside the page's own panel, with the ways back and out", async () => {
  entries = [PARCEL, COMPLEX];
  show(board);
  expect(await screen.findByText(COMPLEX.id)).toBeVisible();
  expect(screen.getByText("첫째 판")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "뒤로" }));
  expect(pop).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button", { name: "닫기" }));
  expect(truncate).toHaveBeenCalledWith(0);
  expect(asked).not.toHaveBeenCalled();
});

it("has nowhere to go back to from the only one, and nothing where none is open", async () => {
  const { unmount } = show(board);
  expect(screen.queryByRole("region")).toBeNull();
  unmount();
  entries = [COMPLEX];
  show(board);
  await screen.findByText(COMPLEX.id);
  expect(screen.queryByRole("button", { name: "뒤로" })).toBeNull();
});

it("offers to load the page again when a panel breaks, and can still be closed", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  entries = [PARCEL];
  show(board);
  // Asked by the door and not by the panel, which here never gets to ask for anything.
  await waitFor(() => expect(asked.mock.calls.flat().join()).toContain(PARCEL.id));
  expect(await screen.findByRole("button", { name: "다시 불러오기" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "닫기" }));
  expect(truncate).toHaveBeenCalledWith(0);
});
