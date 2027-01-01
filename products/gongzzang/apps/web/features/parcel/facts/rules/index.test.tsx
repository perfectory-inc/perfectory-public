import { cleanup, fireEvent, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folded, folds, renderParcel, unfold } from "@/tests/parcel-panel";
import { editionOf, parcel } from "@/tests/parcels";

const home = { zone_code: "UQA122", zone_name: "제2종일반주거지역", inclusion: "포함" } as const;
type Inclusion = "포함" | "저촉" | "접함";
const line = (zone_name: string, inclusion: Inclusion, remark: string | null = null) => ({
  zone_code: `Z${zone_name}`,
  zone_name,
  inclusion,
  remark,
});

describe("a parcel's zones", () => {
  it("shows the source's zone names with 포함/저촉", () => {
    const shop = { zone_code: "UQA220", zone_name: "일반상업지역", inclusion: "저촉" } as const;
    renderParcel(parcel({ land_use_plan: { zones: [home, shop] } }));
    expect(screen.getAllByText("제2종일반주거지역").length).toBeGreaterThan(0);
    expect(screen.getByText("저촉")).toBeTruthy();
  });

  it("shows every official line in the source's words, the ninth on once asked", () => {
    const names = Array.from({ length: 9 }, (_, at) => `시험구역${at}`);
    renderParcel(
      parcel({
        land_use_plan: {
          regulations: [
            line("가축사육제한구역", "포함", "전부제한구역"),
            line("도로구역", "접함"),
            ...names.map((name) => line(name, "포함")),
          ],
        },
      }),
    );
    expect(screen.getByText("전부제한구역")).toBeTruthy();
    expect(screen.queryByText("시험구역8")).toBeNull();
    unfold("규제");
    fireEvent.click(screen.getByRole("button", { name: "3개 더 보기" }));
    for (const name of [...names, "도로구역"]) expect(screen.getByText(name)).toBeTruthy();
    expect(screen.getAllByText("접함")).toHaveLength(1);
  });

  it("tells a parcel the data has not reached from one it says nothing more of", () => {
    renderParcel(parcel());
    expect(folds().at(-1)).toEqual(["규제", "아직 받은 자료가 없어요"]);
    cleanup();
    renderParcel(parcel({ land_use_plan: { zones: [home] } }));
    expect(screen.getByText("용도지역 말고 다른 규제는 자료에 없어요")).toBeTruthy();
    cleanup();
    renderParcel(parcel({ land_use_plan: "withheld" }));
    expect(screen.getByText("지금 볼 수 없는 자료: 토지이용계획")).toBeTruthy();
    expect(folded()).not.toContain("규제");
  });

  it("says the day the data is reflected through once, and none it was not told", () => {
    const land = parcel({
      land_use_plan: { zones: [home], regulations: [line("도로구역", "접함")] },
    });
    renderParcel(land, { edition: editionOf({ land_use_plan: "2026-12-09" }) });
    expect(screen.getAllByText(/2026\.12\.09 자료까지 반영/)).toHaveLength(1);
    cleanup();
    renderParcel(land);
    expect(screen.queryByText(/자료까지 반영/)).toBeNull();
  });
});
