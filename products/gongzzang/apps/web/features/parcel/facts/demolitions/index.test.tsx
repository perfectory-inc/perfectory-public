import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { anchors, parcel, renderParcel } from "@/tests/parcel-panel";

describe("a parcel's demolished buildings", () => {
  it("shows the parcel's 멸실된 건물 in the source's words, newest first", async () => {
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
    expect(await screen.findByText("멸실된 건물 2건")).toBeTruthy();
    expect(anchors()).toContain("멸실 건물");
    expect(screen.getByText("멸실 · 2099.05.05")).toBeTruthy();
    expect(screen.getByText("창고시설 · 일반철골구조 · 연면적 1200.5㎡ · 건축물수 2")).toBeTruthy();
    expect(screen.getByText("철거 · 2098.01.01~2098.03.01")).toBeTruthy();
  });
});
