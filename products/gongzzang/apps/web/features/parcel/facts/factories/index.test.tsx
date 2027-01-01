import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folds, renderParcel } from "@/tests/parcel-panel";
import { parcel } from "@/tests/parcels";

describe("a parcel's registered factories", () => {
  it("shows the parcel's 등록공장 in the source's words, with no source note", () => {
    renderParcel(
      parcel({
        factories: {
          records: [
            { company_name: "가정밀", complex_name: "가산업단지", products: "금형" },
            { company_name: "나공업", complex_name: null, products: null },
          ],
          total: 3,
        },
      }),
    );
    expect(folds().at(-1)).toEqual(["등록공장", "3곳"]);
    expect(screen.getByText("가정밀")).toBeTruthy();
    expect(screen.getByText("단지명 가산업단지 · 생산품 금형")).toBeTruthy();
    expect(screen.getByText("나공업")).toBeTruthy();
    expect(screen.getByText("2곳만 보임 · 전체 3곳")).toBeTruthy();
    expect(screen.queryByText(/전국등록공장현황/)).toBeNull();
  });
});
