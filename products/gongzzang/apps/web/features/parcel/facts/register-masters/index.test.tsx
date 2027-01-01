import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folded, renderParcel } from "@/tests/parcel-panel";
import { parcel } from "@/tests/parcels";

describe("a parcel's site register", () => {
  it("shows the parcel's 총괄표제부 in the register's words, without empty or zero figures", async () => {
    renderParcel(
      parcel({
        register_masters: {
          records: [
            {
              plot_area_m2: 0,
              building_area_m2: 400.25,
              total_floor_area_m2: 800,
              main_purpose_name: "공장",
              main_building_count: 2,
              annex_building_count: 0,
              parking_count: 10,
              permit_date: "2098-01-01",
              start_date: null,
              use_approval_date: "2099-01-01",
            },
          ],
          total: 2,
        },
      }),
    );
    expect(screen.getByText("총괄표제부 2건")).toBeTruthy();
    expect(folded()).toContain("건물");
    expect(screen.getByText("공장")).toBeTruthy();
    expect(
      screen.getByText(
        "건축면적 400.25㎡ · 연면적 800㎡ · 주건축물수 2 · 총주차수 10 · 허가일 2098.01.01 · 사용승인일 2099.01.01",
      ),
    ).toBeTruthy();
    expect(screen.getByText("최근 1건만 보임 · 전체 2건")).toBeTruthy();
    expect(screen.queryByText(/대지면적/)).toBeNull();
  });
});
