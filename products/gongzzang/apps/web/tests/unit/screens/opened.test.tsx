import { dehydrate, QueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { prerender } from "react-dom/static";
import { beforeEach, expect, it, vi } from "vitest";
// The door loads these two on its own. Here they are loaded first, so that no test waits for code.
import "@/features/parcel/fact-words";
import { listingPanelKey } from "@/lib/listings/platform";
import { KINDS } from "@/lib/panel/codec";
import type { PanelStackEntry } from "@/lib/panel/types";
import { parcelQuery } from "@/lib/parcels/parcel";
import { OpenBoard } from "@/screens/find/open-board";
import { FirstReadProvider, PANELS } from "@/screens/find/opened";
import { parcel } from "@/tests/parcels";
import { framed, show } from "@/tests/show";

const COMPLEX: PanelStackEntry = {
  kind: "complex",
  id: "7df3859c-1e0a-51fa-8b7d-9a1c2e3f4a5b",
  view: "summary",
};
const PARCEL: PanelStackEntry = { kind: "parcel", id: "9999900000100120003", view: "summary" };
const LISTING: PanelStackEntry = {
  kind: "listing",
  id: "00000000-0000-7000-8000-000000000001",
  view: "summary",
};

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
let code: Promise<void> | undefined;
vi.mock("@/screens/find/trades-panel", async () => {
  await code;
  return { default: () => <p>실거래 판</p> };
});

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

it("shows what the server read for the panel, which asks for itself only when that did not come", async () => {
  const ask = vi.fn(async () => new Response(null, { status: 404 }));
  vi.stubGlobal("fetch", ask);
  const open = (came: boolean) => {
    const read = new QueryClient();
    if (came) read.setQueryData(listingPanelKey(LISTING.id), null);
    const first = { of: LISTING, state: Promise.resolve(dehydrate(read)) };
    return act(async () => show(<FirstReadProvider value={first}>{board}</FirstReadProvider>));
  };
  entries = [LISTING];
  const { unmount } = await open(true);
  // The panel's own code is really loaded first.
  await screen.findByText("매물을 찾을 수 없어요", {}, { timeout: 10_000 });
  expect(ask).not.toHaveBeenCalled();
  unmount();
  await open(false);
  await waitFor(() => expect(ask).toHaveBeenCalledOnce());
  vi.unstubAllGlobals();
}, 20_000);

it("keeps the parcel's panel the server drew until its code comes", async () => {
  const trades = { ...PARCEL, view: "trades" } as const;
  entries = [trades];
  const read = new QueryClient();
  read.setQueryData(parcelQuery(PARCEL.id).queryKey, parcel());
  const first = { of: trades, state: Promise.resolve(dehydrate(read)) };
  const container = document.body.appendChild(document.createElement("div"));
  const { prelude } = await prerender(
    framed(<FirstReadProvider value={first}>{board}</FirstReadProvider>),
  );
  container.innerHTML = await new Response(prelude).text();
  // The browser has none of the code the server had.
  vi.resetModules();
  const coming = Promise.withResolvers<void>();
  code = coming.promise;
  const { OpenBoard: Board } = await import("@/screens/find/open-board");
  const { FirstReadProvider: Provider } = await import("@/screens/find/opened");
  await act(async () =>
    show(
      <Provider value={first}>
        <Board behind="지도">{board.props.children}</Board>
      </Provider>,
      { container },
    ),
  );
  expect(screen.getByText("실거래 판")).toBeVisible();
  expect(screen.queryByText("자세히")).toBeNull();
  await act(async () => coming.resolve());
  expect(screen.getByText("실거래 판")).toBeVisible();
  expect(asked).not.toHaveBeenCalled();
});

it("offers to load the page again when a panel breaks, and can still be closed", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  entries = [PARCEL];
  asked.mockImplementation(async () => Response.json(parcel()));
  show(board);
  expect(await screen.findByRole("button", { name: "다시 불러오기" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "닫기" }));
  expect(truncate).toHaveBeenCalledWith(0);
});
