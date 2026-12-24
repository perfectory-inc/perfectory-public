import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { expect, it, vi } from "vitest";

import { BuildingUnsaid } from "@/components/panels/listing/building-unsaid";
import { BuildingNotServedError } from "@/lib/api/building-edge";
import { fetchBuildings } from "@/lib/api/buildings";
import koMessages from "@/lib/i18n/messages/listings.ko.json";

vi.mock("@/lib/api/buildings", () => ({ fetchBuildings: vi.fn() }));

const pnu = "9999900101100010000";
const two = { buildings: [{ total_area_m2: 300 }, { total_area_m2: 94.5 }] };

it.each([
  ["names two", () => Promise.resolve(two), "대장에 건물 2동 · 394.5㎡ (119.3평). 매물에 드는지는"],
  ["names none", () => Promise.reject(new BuildingNotServedError(pnu)), "대장에도 건물이 없어요"],
  ["cannot be read", () => new Promise(() => undefined), /^등록한 분이 적지 않았어요$/],
])(
  "says the listing names no building, and what a register that %s says",
  async (_, read, said) => {
    vi.mocked(fetchBuildings).mockImplementation(read as never);
    const { container } = render(
      <QueryClientProvider client={new QueryClient()}>
        <NextIntlClientProvider locale="ko" messages={koMessages}>
          <BuildingUnsaid pnus={[pnu]} />
        </NextIntlClientProvider>
      </QueryClientProvider>,
    );
    await vi.waitFor(() => expect(container.textContent).toMatch(said));
  },
);
