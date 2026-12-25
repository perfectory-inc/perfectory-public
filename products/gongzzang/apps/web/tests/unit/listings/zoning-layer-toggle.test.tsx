import { fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { describe, expect, it } from "vitest";
import { ZoningLayerToggle } from "@/components/listings/zoning-layer-toggle";
import koMessages from "@/lib/i18n/ko.json";

function fakeMapbox() {
  const filters = new Map<string, unknown>();
  return {
    filters,
    getLayer: (id: string) =>
      ["zoning-fill", "zoning-outline", "zoning@z10-fill", "zoning@z10-outline"].includes(id)
        ? { id }
        : undefined,
    setFilter: (id: string, filter: unknown[] | null) => {
      filters.set(id, filter);
    },
  };
}

function renderToggle(mb: ReturnType<typeof fakeMapbox>) {
  render(
    <NextIntlClientProvider locale="ko" messages={koMessages} onError={() => {}}>
      <ZoningLayerToggle mapbox={mb} />
    </NextIntlClientProvider>,
  );
}

const codes = (mb: ReturnType<typeof fakeMapbox>, id: string) =>
  (mb.filters.get(id) as [string, unknown, [string, string[]]])[2][1];

const families = () => screen.getAllByRole("button").filter((b) => b.hasAttribute("aria-pressed"));

describe("zoning layer toggle", () => {
  it("starts folded behind one button, with every family off and the layers filtered to nothing", () => {
    const mb = fakeMapbox();
    renderToggle(mb);
    expect(families()).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "규제 구역" }));
    expect(families().map((b) => b.getAttribute("aria-pressed"))).toEqual(Array(5).fill("false"));
    expect(codes(mb, "zoning-fill")).toEqual([]);
    expect(codes(mb, "zoning-outline")).toEqual([]);
  });

  it("shows a family's layers when pressed and hides them when pressed again", () => {
    const mb = fakeMapbox();
    renderToggle(mb);
    fireEvent.click(screen.getByRole("button", { name: "규제 구역" }));
    const greenbelt = screen.getByRole("button", { name: "개발제한구역" });

    fireEvent.click(greenbelt);
    expect(greenbelt.getAttribute("aria-pressed")).toBe("true");
    expect(codes(mb, "zoning-fill")).toEqual(["D032"]);
    // The low-zoom band draws the same zones and follows the same toggle.
    expect(codes(mb, "zoning@z10-outline")).toEqual(["D032"]);
    // Folded away, the button still says one is on.
    expect(screen.getByRole("button", { name: "규제 구역 1" })).toBeInTheDocument();

    fireEvent.click(greenbelt);
    expect(greenbelt.getAttribute("aria-pressed")).toBe("false");
    expect(codes(mb, "zoning-fill")).toEqual([]);
  });

  it("offers no family the map has nothing of, and says what is missing once one is on", () => {
    renderToggle(fakeMapbox());
    fireEvent.click(screen.getByRole("button", { name: "규제 구역" }));
    expect(screen.queryByRole("button", { name: /산지/ })).toBeNull();
    const useDistrict = screen.getByRole("button", { name: "용도지역" });
    fireEvent.click(useDistrict);
    expect(useDistrict).toHaveTextContent("아직 준비 중인 구역: 관리지역");
  });
});
