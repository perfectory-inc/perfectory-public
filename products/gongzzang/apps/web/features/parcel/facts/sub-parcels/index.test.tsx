import { fireEvent, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { folded, opened, renderParcel, unfold } from "@/tests/parcel-panel";
import { PLACE, PNU, parcel, placeOf } from "@/tests/parcels";

it("shows 부속지번 both ways, each other parcel by its 지번 and 대장종류", () => {
  const own = { place_id: PLACE, pnu: PNU, jibun: "12-3", role: "site", state: "live" } as const;
  const other = "9999900000100020000";
  const known = { place_id: placeOf(other), pnu: other, jibun: "2", state: "live" } as const;
  const unknown = { jibun: "산 12-3", role: "site", state: "unknown" } as const;
  renderParcel(
    parcel({
      building_sites: [
        {
          register_pk: "synthetic-1",
          register_kind_name: "일반건축물",
          lot_total: 2,
          lots: [own, { ...known, role: "attached" }],
        },
        {
          register_pk: "synthetic-2",
          register_kind_name: "표제부",
          lot_total: 2,
          lots: [unknown, { ...own, role: "attached" }],
        },
      ],
    }),
  );
  expect(screen.getByText("이 필지 건물이 함께 선 필지 1건")).toBeTruthy();
  expect(folded()).toContain("건물");
  expect(screen.getByText("2 · 일반건축물")).toBeTruthy();
  expect(screen.getByText("이 필지에 걸친 다른 필지의 건물 1건")).toBeTruthy();
  expect(screen.getByText("산 12-3 · 표제부")).toBeTruthy();
  // A parcel the registry has no place of is named, not linked.
  unfold("건물");
  fireEvent.click(screen.getByRole("button", { name: /일반건축물/ }));
  expect(opened).toEqual([{ kind: "parcel", id: placeOf(other), view: "summary" }]);
  expect(screen.queryByRole("button", { name: /표제부/ })).toBeNull();
});
