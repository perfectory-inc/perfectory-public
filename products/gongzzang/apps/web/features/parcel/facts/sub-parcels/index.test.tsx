import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folded, opened, parcel, renderParcel, unfold } from "@/tests/parcel-panel";

describe("a parcel's shared buildings", () => {
  it("shows 부속지번 both ways, each other parcel by its 지번 and 대장종류", async () => {
    renderParcel(parcel(), {
      subParcels: {
        on_other_parcels: [
          {
            mgmt_key: "synthetic-1",
            register_kind_name: "일반건축물",
            other_pnu: "9999900000100020000",
            other_jibun: "99999-00001-0-0002-0000",
          },
        ],
        on_other_total: 1,
        from_other_parcels: [
          {
            mgmt_key: "synthetic-2",
            register_kind_name: "표제부",
            other_pnu: null,
            other_jibun: "99999-00001-1-0012-0003",
          },
        ],
        from_other_total: 1,
      },
    });
    expect(await screen.findByText("이 필지 건물이 함께 선 필지 1건")).toBeTruthy();
    expect(folded()).toContain("건물");
    expect(screen.getByText("2 · 일반건축물")).toBeTruthy();
    expect(screen.getByText("이 필지에 걸친 다른 필지의 건물 1건")).toBeTruthy();
    expect(screen.getByText("산 12-3 · 표제부")).toBeTruthy();
    // A parcel Foundation has no PNU for is named, not linked.
    unfold("건물");
    fireEvent.click(screen.getByRole("button", { name: /일반건축물/ }));
    expect(opened).toEqual([{ kind: "parcel", id: "9999900000100020000", view: "summary" }]);
    expect(screen.queryByRole("button", { name: /표제부/ })).toBeNull();
  });
});
