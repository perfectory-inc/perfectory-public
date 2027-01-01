import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folded, folds, renderParcel } from "@/tests/parcel-panel";
import { parcel } from "@/tests/parcels";

describe("a parcel's building permits", () => {
  it("shows the parcel's 건축인허가 in the register's words, without empty or zero figures", async () => {
    renderParcel(
      parcel({
        building_permits: {
          records: [
            {
              permit_pk: "99999-1",
              building_total: 0,
              arch_kind_name: "신축",
              main_purpose_name: "공장",
              plot_area_m2: 1000.5,
              building_area_m2: 0,
              total_floor_area_m2: 800,
              permit_date: "2098-01-01",
              start_scheduled_date: null,
              start_delayed_date: null,
              start_actual_date: "2098-03-01",
              use_approval_date: null,
              indoor_self_parking_count: 12,
              outdoor_self_parking_count: 0,
              indoor_mechanical_parking_count: 3,
            },
          ],
          total: 3,
          register_change_total: 0,
        },
      }),
    );
    expect(folds().at(-1)).toEqual(["인허가 · 멸실", "건축인허가 3건"]);
    expect(folded()).toContain("인허가 · 멸실");
    expect(screen.getByText("신축 · 공장")).toBeTruthy();
    expect(
      screen.getByText(
        "대지면적 1,000.5㎡ · 연면적 800㎡ · 건축허가일 2098.01.01 · 실제착공일 2098.03.01 · 옥내자주식 12대 · 옥내기계식 3대",
      ),
    ).toBeTruthy();
    expect(screen.getByText("최근 1건만 보임 · 전체 3건")).toBeTruthy();
  });

  it("shows the permit family's other files on a parcel without a permit, in the register's words", async () => {
    renderParcel(
      parcel({
        building_permits: {
          records: [],
          total: 0,
          register_change_total: 0,
          temporary_buildings: {
            total: 2,
            records: [
              {
                main_purpose_name: "창고시설",
                structure_name: "컨테이너조",
                building_area_m2: 30,
                total_floor_area_m2: 0,
                plot_area_m2: null,
                ground_floor_count: 1,
                existence_expiry_date: "2099-12-31",
              },
            ],
          },
          regular_inspections: {
            total: 1,
            records: [
              {
                inspection_agency_name: "기관",
                inspection_start_date: "2098-01-02",
                processed_date: null,
              },
            ],
          },
          site_locations: null,
          housing_permits: {
            total: 1,
            records: [
              {
                purpose_name: "공동주택",
                structure_name: null,
                total_household_count: 150,
                main_building_count: 3,
                total_floor_area_m2: 12000.5,
                approval_date: "2098-01-15",
                start_scheduled_date: null,
                start_actual_date: "2098-07-10",
                use_inspection_scheduled_date: null,
                use_inspection_date: null,
              },
            ],
          },
        },
      }),
    );
    expect(await screen.findByText("가설건축물 2건")).toBeTruthy();
    // The 주택인허가 기본개요 is one more list of the same section, in the provider's words.
    expect(screen.getByText("주택인허가 1건")).toBeTruthy();
    expect(
      screen.getByText(
        "총세대수 150세대 · 주건축물수 3 · 연면적 12,000.5㎡ · 승인일 2098.01.15 · 착공일 2098.07.10",
      ),
    ).toBeTruthy();
    expect(folded()).toContain("인허가 · 멸실");
    expect(screen.queryByText(/^건축인허가 \d+건$/)).toBeNull();
    expect(screen.getByText("창고시설 · 컨테이너조")).toBeTruthy();
    expect(
      screen.getByText("건축면적 30㎡ · 지상층수 1 · 가설건축물존치만료일 2099.12.31"),
    ).toBeTruthy();
    expect(screen.getByText("최근 1건만 보임 · 전체 2건")).toBeTruthy();
    expect(screen.getByText("건축물 정기점검 1건")).toBeTruthy();
    expect(screen.getByText("점검시작일 2098.01.02")).toBeTruthy();
    expect(screen.queryByText(/대지위치/)).toBeNull();
  });
});
