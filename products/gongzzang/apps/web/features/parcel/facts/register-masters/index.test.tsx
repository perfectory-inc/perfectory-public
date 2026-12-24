import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { anchors, parcel, renderParcel } from "@/tests/parcel-panel";

describe("a parcel's site register", () => {
  it("shows the parcel's 총괄표제부 in the register's words, without empty or zero figures", async () => {
    renderParcel(parcel(), {
      registerMasters: {
        records: [
          {
            plot_area_m2: "0",
            building_area_m2: "400.25",
            total_floor_area_m2: "800",
            main_purpose_name: "공장",
            main_building_count: "2",
            annex_building_count: "0",
            parking_count: "10",
            permit_date: "20980101",
            start_date: null,
            use_approval_date: "20990101",
          },
        ],
        total: 2,
      },
    });
    expect(await screen.findByText("총괄표제부 2건")).toBeTruthy();
    expect(anchors()).toContain("총괄표제부");
    expect(screen.getByText("공장")).toBeTruthy();
    expect(screen.getByText("건축면적 400.25㎡ · 연면적 800㎡")).toBeTruthy();
    expect(screen.getByText("주건축물수 2 · 총주차수 10")).toBeTruthy();
    expect(screen.getByText("허가일 2098.01.01 · 사용승인일 2099.01.01")).toBeTruthy();
    expect(screen.getByText("최근 1건만 보임 · 전체 2건")).toBeTruthy();
    expect(screen.queryByText(/대지면적/)).toBeNull();
  });
});
