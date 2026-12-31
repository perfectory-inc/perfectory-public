import { Panel } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { beforeEach, expect, it, vi } from "vitest";
import ko from "@/lib/i18n/ko.json";
import find from "@/lib/i18n/messages/find.ko.json";
import { useComplexCards } from "@/screens/find/complex-list";
import { useMapStore } from "@/stores/map";

vi.mock("next/navigation", () => ({
  usePathname: () => "/listings",
  useSearchParams: () => new URLSearchParams(),
}));

const one = (code: string, name: string, area: string, parent: string | null = null) => ({
  complex_id: `id-${code}`,
  official_complex_code: code,
  name,
  kind: "national",
  official_area_sqm: area,
  parent_official_complex_code: parent,
  profile_object_key: "k",
});
vi.mock("@/lib/api/complexes", async (original) => ({
  ...(await original<typeof import("@/lib/api/complexes")>()),
  complexIndexQuery: {
    queryKey: ["complex-index"],
    queryFn: async () => ({
      complexes: [
        {
          ...one("900010", "가상단지", "3000000"),
          part_complex_ids: ["id-900011", "id-900012"],
        },
        one("900011", "가상단지(가지구)", "1000000", "900010"),
        one("900012", "가상단지(나지구)", "2000000", "900010"),
        one("900020", "먼단지", "500000"),
      ],
    }),
  },
}));
vi.mock("@/lib/listings/platform", async (original) => ({
  ...(await original<typeof import("@/lib/listings/platform")>()),
  fetchComplexCounts: async () =>
    new Map([
      ["id-900011", 3],
      ["id-900012", 9],
    ]),
}));

function List() {
  return <Panel title="목록" cards={useComplexCards().cards} />;
}
const names = () => screen.queryAllByRole("button").map((it) => it.getAttribute("aria-label"));
const show = () =>
  render(
    <NextIntlClientProvider locale="ko" messages={{ ...ko, ...find }}>
      <QueryClientProvider client={new QueryClient()}>
        <List />
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );

beforeEach(() => useMapStore.setState({ box: "1,1,2,2", complexes: undefined }));

it("lists what the map draws, widest first: the parts where only they are drawn, the whole once", async () => {
  useMapStore.setState({ complexes: ["id-900011", "id-900012"] });
  show();
  expect(await screen.findByText("산업단지 2곳")).toBeTruthy();
  await screen.findByText("매물 9개");
  expect(names()).toEqual(["가상단지(나지구), 매물 9개", "가상단지(가지구), 매물 3개"]);
  act(() => useMapStore.setState({ complexes: ["id-900010", "id-900011", "id-900020"] }));
  // One drawn by its parts has what stands in them; one with none says so.
  expect(names()).toEqual(["가상단지, 매물 12개", "먼단지"]);
  expect(screen.getAllByText("지금 나온 매물이 없어요")).toHaveLength(1);
  act(() => useMapStore.setState({ complexes: [] }));
  expect(screen.getByText("여기에는 산업단지가 없어요")).toBeTruthy();
});

it("lists every complex when the map draws none", async () => {
  useMapStore.setState({ complexes: null });
  show();
  expect(await screen.findByText("산업단지 2곳")).toBeTruthy();
});
