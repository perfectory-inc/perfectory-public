// apps/web/lib/panel/panel-entry-view.test.tsx
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import ky from "ky";
import { NextIntlClientProvider } from "next-intl";
import type React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fetchParcel } from "@/lib/api/parcels";
import messages from "@/lib/i18n/ko.json";
import { PanelEntryView } from "./panel-entry-view";
import { _resetRegistryForTests, defineKind, defineView } from "./registry";
import type { PanelStackEntry } from "./types";

// Mock usePanelStack to avoid Next.js navigation
vi.mock("./use-panel-stack", () => ({
  usePanelStack: () => ({
    stack: { v: 1, entries: [] },
    push: () => {},
    pop: () => {},
    truncate: () => {},
  }),
}));

afterEach(() => {
  _resetRegistryForTests();
  vi.clearAllMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const ThrowingComponent = () => {
  throw new Error("registry component blew up");
};

function makeRegistry({
  summaryComponent = ThrowingComponent,
  summaryFetcher = async () => ({ ok: true }),
}: {
  summaryComponent?: React.ComponentType<{
    entry: Extract<PanelStackEntry, { kind: "parcel" }>;
    data: { ok: boolean };
  }>;
  summaryFetcher?: (id: string, signal?: AbortSignal) => Promise<{ ok: boolean }>;
} = {}) {
  defineKind({
    kind: "parcel",
    idPattern: /^\d{19}$/,
    views: {
      summary: defineView({
        component: summaryComponent,
        fetcher: summaryFetcher,
        staleTime: 1000,
        links: [],
      }),
      buildings: {
        component: () => null,
        fetcher: async () => ({ items: [] }),
        staleTime: 1000,
        links: [],
      },
      floors: {
        component: () => null,
        fetcher: async () => ({ buildings: [] }),
        staleTime: 1000,
        links: [],
      },
      listings: {
        component: () => null,
        fetcher: async () => ({
          listings: [],
          total: 0,
          page: 0,
          size: 0,
          has_next: false,
        }),
        staleTime: 1000,
        links: [],
      },
    },
    authGate: { required: false },
    i18nNamespace: "panels.parcel",
  });
}

function renderWithQuery(ui: React.ReactNode) {
  // disable retries so the test does not loop
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <NextIntlClientProvider locale="ko" messages={messages}>
      <QueryClientProvider client={qc}>{ui}</QueryClientProvider>
    </NextIntlClientProvider>,
  );
}

describe("PanelEntryView error handling", () => {
  // Suppress React's expected error logging for this test
  beforeEach(() => {
    vi.spyOn(console, "error").mockImplementation(() => {});
  });

  it("routes a synchronous registry render exception through the error card", async () => {
    makeRegistry();
    renderWithQuery(
      <PanelEntryView entry={{ kind: "parcel", id: "9999900501107370000", view: "summary" }} />,
    );
    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(messages.panels.parcel.errors.loadFailed);
    });
  });

  it("leaves rejected fetches on the TanStack Query error path", async () => {
    makeRegistry({
      summaryComponent: () => <div>registry view rendered</div>,
      summaryFetcher: async () => {
        throw new Error("panel fetch failed");
      },
    });

    renderWithQuery(
      <PanelEntryView entry={{ kind: "parcel", id: "9999900501107370000", view: "summary" }} />,
    );

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(messages.panels.parcel.errors.loadFailed);
    });
    // The error's own words are ours, not the reader's.
    expect(screen.queryByText(/panel fetch failed/)).not.toBeInTheDocument();
    expect(screen.queryByText("registry view rendered")).not.toBeInTheDocument();
  });

  it.each([
    [404, "status", messages.panels.parcel.empty, 0],
    [503, "alert", messages.queryState.server, 1],
  ])(
    "tells a parcel that has no document from a failure: %i",
    async (status, role, said, again) => {
      vi.stubGlobal("fetch", async () => new Response(null, { status }));
      makeRegistry({ summaryFetcher: fetchParcel as never });
      renderWithQuery(
        <PanelEntryView entry={{ kind: "parcel", id: "9999900501107370000", view: "summary" }} />,
      );
      await waitFor(() => expect(screen.getByRole(role)).toHaveTextContent(said));
      expect(screen.queryAllByRole("button", { name: messages.queryState.again })).toHaveLength(
        again,
      );
    },
  );

  it("does not offer to ask again for what our server says is not there", async () => {
    vi.stubGlobal("fetch", async () => new Response(null, { status: 404 }));
    makeRegistry({
      summaryFetcher: () => ky.get("https://api.example.test/", { retry: 0 }).json(),
    });
    renderWithQuery(
      <PanelEntryView entry={{ kind: "parcel", id: "9999900501107370000", view: "summary" }} />,
    );
    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent(messages.queryState.missing),
    );
    expect(screen.queryByRole("button")).toBeNull();
  });
});
