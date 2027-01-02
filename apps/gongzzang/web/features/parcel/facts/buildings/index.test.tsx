import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { folds, opened, PNU, parcel, renderParcel } from "@/tests/parcel-panel";

const NOW = "9999900001100120003";

describe("a parcel's buildings", () => {
  it.each([
    [404, "건축물대장에서 찾은 건물이 없어요", "다시 불러오기"],
    [503, "다시 불러오기", "건축물대장에서 찾은 건물이 없어요"],
  ])("tells no building in the register from a failure: %i", async (status, said, unsaid) => {
    // Only the building document fails: every other read is answered or missing.
    renderParcel(parcel(), { buildings: undefined }, async (url) => {
      // Whichever of its numbers the parcel was opened by.
      if (url.includes("/v1/places:lookup")) return Response.json({ current_code: NOW });
      return new Response(null, { status: url.includes("building") ? status : 404 });
    });
    expect(await screen.findByText(said)).toBeTruthy();
    expect(screen.queryByText(unsaid)).toBeNull();
  });

  it("does not say a parcel that ended has no building", async () => {
    const read = vi.fn(async (url: string) =>
      url.includes("/v1/places:lookup")
        ? Response.json({ current_code: null })
        : new Response(null, { status: 404 }),
    );
    renderParcel(parcel(), { buildings: undefined }, read);
    await waitFor(() => expect(read.mock.calls.join(" ")).toContain("building"));
    await act(() => new Promise((answered) => setTimeout(answered, 50)));
    expect(screen.queryByText("건축물대장에서 찾은 건물이 없어요")).toBeNull();
  });

  it("says the floor area its site's record says, not its buildings added up", () => {
    const building = (id: string, total_area_m2: number) => ({
      id,
      name: "",
      purpose: "공장",
      total_area_m2,
      units: [],
    });
    renderParcel(parcel(), {
      buildings: { buildings: [building("b1", 1200), building("b2", 300)], unlinked_units: [] },
      registerMasters: { records: [{ total_floor_area_m2: "1200" }], total: 1 },
    });
    expect(folds()[1]).toEqual(["건물", "건축물 2동 · 땅 전체 연면적 1,200㎡"]);
  });

  it("says what the register says of the whole site, and which building is an annex", () => {
    const one = { name: "", structure: null, total_area_m2: 700, units: [] };
    const site = { parking_count: 31, building_coverage_ratio: 0.01, floor_area_ratio: 199.988 };
    renderParcel(parcel(), {
      buildings: {
        site,
        buildings: [
          { ...one, id: "b1", purpose: "공장", approved_at: "2001-03-04", built_year: 2001 },
          { ...one, id: "b2", purpose: "창고", is_annex: true, built_year: 1999 },
        ],
        unlinked_units: [],
      },
    });
    // The document leaves the area out, so the buildings are not added up to it.
    expect(folds()[1]).toEqual(["건물", "건축물 2동"]);
    const beside = (name: string) => screen.queryByText(name)?.nextElementSibling?.textContent;
    expect([beside("주차"), beside("건폐율"), beside("용적률"), beside("연면적")]).toEqual([
      "31대",
      "0.01%",
      "199.99%",
      undefined,
    ]);
    expect(screen.getByText(/2001\.03\.04 사용승인$/)).toBeTruthy();
    expect(screen.getByText(/^부속건축물 · .*1999년 사용승인$/)).toBeTruthy();
  });

  it("counts the parcel's buildings, and opens the one pressed", () => {
    renderParcel(parcel(), {
      buildings: {
        buildings: [
          {
            id: "b1",
            name: "",
            purpose: "업무시설",
            structure: "철골철근콘크리트구조",
            total_area_m2: 1200,
            stories: 5,
            below_ground_floors: 1,
            built_year: 2001,
            approved_at: null,
            units: [],
          },
          {
            id: "b2",
            name: "",
            purpose: "창고시설",
            structure: "일반철골구조",
            total_area_m2: 300,
            stories: 2,
            below_ground_floors: 0,
            built_year: 2001,
            approved_at: null,
            units: [],
          },
        ],
        unlinked_units: [],
      },
    });
    expect(folds()[1]).toEqual(["건물", "건축물 2동 · 땅 전체 연면적 1,500㎡"]);
    expect(screen.getByText("업무시설")).toBeTruthy();
    expect(screen.getByText(/지상 5층 \/ 지하 1층/)).toBeTruthy();
    expect(screen.getByText(/지상 2층/)).toBeTruthy();
    expect(screen.queryByText(/지하 0층/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /창고시설/ }));
    expect(opened).toEqual([{ kind: "building", id: `${PNU}-b2`, view: "summary" }]);
  });
});
