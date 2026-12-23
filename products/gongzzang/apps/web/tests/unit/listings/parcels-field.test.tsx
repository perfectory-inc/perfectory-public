import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ParcelsField } from "@/components/listings/parcels-field";
import koMessages from "@/lib/i18n/ko.json";
import listings from "@/lib/i18n/messages/listings.ko.json";

const PNU = "9999900101100120003";
const answers: [string, unknown][] = [
  [
    "/v1/search",
    {
      lots: [{ pnu: PNU, place_id: "p1", label: "가상로 1", matched: "exact" }],
      groups: [
        {
          kind: "region",
          hits: [
            { name_id: "r:1", name: "가상동", display_name: "가상동", lat: 36.1235, lon: 127.1235 },
          ],
        },
      ],
    },
  ],
  [
    "/v1/parcels/by-pnu/",
    {
      schema_version: "1",
      pnu: PNU,
      legal_dong: { name: "가상도 가상시 가상동" },
      characteristics: { area_m2: 330.5, land_category: "공장용지" },
    },
  ],
];

const sent = vi.fn();

function Form() {
  const [pnus, setPnus] = useState<string[]>([]);
  return (
    <form onSubmit={sent}>
      <ParcelsField value={pnus} onChange={setPnus} error={undefined} inputRef={() => {}} />
    </form>
  );
}

afterEach(() => vi.unstubAllGlobals());

describe("ParcelsField", () => {
  it("finds a parcel by its address, shows its address and area, and takes it off again", async () => {
    vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
      const url = String(input instanceof Request ? input.url : input);
      const found = answers.find(([path]) => url.includes(path));
      return found ? Response.json(found[1]) : new Response(null, { status: 404 });
    });
    render(
      <QueryClientProvider client={new QueryClient()}>
        <NextIntlClientProvider locale="ko" messages={{ ...koMessages, ...listings }}>
          <Form />
        </NextIntlClientProvider>
      </QueryClientProvider>,
    );
    const search = screen.getByRole("combobox", { name: "매물 주소" }) as HTMLInputElement;
    fireEvent.change(search, { target: { value: "가상로 1" } });
    const lot = await screen.findByRole("button", { name: "가상로 1" });
    // A region is no parcel: a form does not offer it.
    expect(screen.queryByRole("button", { name: "가상동" })).toBeNull();
    fireEvent.click(lot);

    expect(await screen.findByText("가상도 가상시 가상동 12-3")).toBeDefined();
    expect(screen.getByText("330.5㎡ (100.0평) · 공장용지")).toBeDefined();
    expect(search.value).toBe("");

    fireEvent.click(screen.getByRole("button", { name: "가상도 가상시 가상동 12-3 빼기" }));
    await waitFor(() => expect(screen.queryByRole("list", { name: "고른 주소" })).toBeNull());
    expect(document.activeElement).toBe(search);
  });
});
