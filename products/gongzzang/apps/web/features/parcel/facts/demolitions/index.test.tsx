import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folds, renderParcel } from "@/tests/parcel-panel";
import { parcel } from "@/tests/parcels";

describe("a parcel's demolished buildings", () => {
  it("shows the parcel's 없어진 건물 in the source's words, newest first", () => {
    renderParcel(
      parcel({
        demolitions: {
          records: [
            {
              demolition_kind_name: "멸실",
              demolition_loss_date: "2099-05-05",
              demolition_start_date: "2099-04-01",
              main_purpose_name: "창고시설",
              structure_name: "일반철골구조",
              total_floor_area_m2: 1200.5,
              building_count: 2,
            },
            {
              demolition_kind_name: "철거",
              demolition_start_date: "2098-01-01",
              demolition_end_date: "2098-03-01",
              main_purpose_name: "공장",
            },
            { demolition_kind_name: "해체" },
          ],
          total: 3,
        },
      }),
    );
    expect(folds().at(-1)).toEqual(["인허가 · 멸실", "없어진 건물 3건"]);
    expect(screen.getByText("멸실 · 2099.05.05")).toBeTruthy();
    expect(
      screen.getByText("창고시설 · 일반철골구조 · 연면적 1,200.5㎡ · 건축물수 2"),
    ).toBeTruthy();
    expect(screen.getByText("철거 · 2098.01.01~2098.03.01")).toBeTruthy();
    expect(screen.getByText("해체")).toBeTruthy();
  });

  it("says a register was closed where no demolition was reported, and dates each fact by its own", () => {
    const closed = {
      register_closure_kind_name: "말소",
      register_closure_date: "2099-06-01",
      use_approval_date: "2070-01-02",
      main_purpose_name: "공장",
      total_floor_area_m2: 0,
    };
    const report = { demolition_kind_name: "멸실", demolition_loss_date: "2099-05-05" };
    renderParcel(
      parcel({ demolitions: { records: [closed, { ...closed, ...report }], total: 2 } }),
    );
    expect(screen.getByText("건축물대장 말소 · 2099.06.01")).toBeTruthy();
    expect(screen.getByText("공장 · 사용승인 2070.01.02")).toBeTruthy();
    expect(screen.getByText("멸실 · 2099.05.05")).toBeTruthy();
    expect(
      screen.getByText("건축물대장 말소 2099.06.01 · 공장 · 사용승인 2070.01.02"),
    ).toBeTruthy();
    expect(screen.queryByText(/철거됨|연면적/)).toBeNull();
  });
});
