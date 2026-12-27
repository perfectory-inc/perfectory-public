import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folds, parcel, renderParcel } from "@/tests/parcel-panel";

describe("a parcel's demolished buildings", () => {
  it("shows the parcel's 없어진 건물 in the source's words, newest first", () => {
    renderParcel(parcel(), {
      demolitions: {
        records: [
          {
            demolition_kind_name: "멸실",
            demolition_loss_date: "20990505",
            main_purpose_name: "창고시설",
            structure_name: "일반철골구조",
            total_floor_area_m2: "1200.5",
            building_count: "2",
          },
          {
            demolition_kind_name: "철거",
            demolition_start_date: "20980101",
            demolition_end_date: "20980301",
            main_purpose_name: "공장",
          },
        ],
        total: 2,
      },
    });
    expect(folds().at(-1)).toEqual(["인허가 · 멸실", "없어진 건물 2건"]);
    expect(screen.getByText("멸실 · 2099.05.05")).toBeTruthy();
    expect(screen.getByText("창고시설 · 일반철골구조 · 연면적 1200.5㎡ · 건축물수 2")).toBeTruthy();
    expect(screen.getByText("철거 · 2098.01.01~2098.03.01")).toBeTruthy();
  });

  it("says a register was closed where no demolition was reported, and dates each fact by its own", () => {
    const closed = {
      register_closure_kind_name: "말소",
      register_closure_date: "20990601",
      use_approval_date: "20700102",
      main_purpose_name: "공장",
      total_floor_area_m2: "0",
    };
    const report = { demolition_kind_name: "멸실", demolition_loss_date: "20990505" };
    renderParcel(parcel(), {
      demolitions: { records: [closed, { ...closed, ...report }], total: 2 },
    });
    expect(screen.getByText("건축물대장 말소 · 2099.06.01")).toBeTruthy();
    expect(screen.getByText("공장 · 사용승인 2070.01.02")).toBeTruthy();
    expect(screen.getByText("멸실 · 2099.05.05")).toBeTruthy();
    expect(
      screen.getByText("건축물대장 말소 2099.06.01 · 공장 · 사용승인 2070.01.02"),
    ).toBeTruthy();
    expect(screen.queryByText(/철거됨|연면적/)).toBeNull();
  });
});
