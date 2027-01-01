import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folded, folds, opened, renderParcel } from "@/tests/parcel-panel";
import { PLACE, parcel } from "@/tests/parcels";

const building = (n: number, extra: object = {}) => ({
  register_pk: `99999-${n}`,
  purpose_name: "공장",
  unit_count: 0,
  ...extra,
});
const standing = (buildings: ReturnType<typeof building>[], extra: object = {}) =>
  parcel({ buildings: { buildings, unlinked_unit_count: 0, ...extra } });
const beside = (name: string) => screen.queryByText(name)?.nextElementSibling?.textContent;

describe("a parcel's buildings", () => {
  it("tells no building in the register from a register that has not been read", () => {
    renderParcel(parcel());
    expect(screen.getByText("건축물대장에서 찾은 건물이 없어요")).toBeTruthy();
  });

  it.each(["not_yet", "withheld"] as const)("does not say there is none when it is %s", (state) => {
    renderParcel(parcel({ buildings: state }));
    expect(screen.queryByText("건축물대장에서 찾은 건물이 없어요")).toBeNull();
    expect(folded()).not.toContain("건물");
  });

  it("says the floor area its site's record says, not its buildings added up", () => {
    renderParcel(
      standing([building(1, { floor_area_m2: 1200 }), building(2, { floor_area_m2: 300 })], {
        site: { floor_area_m2: 1200 },
      }),
    );
    expect(folds()[1]).toEqual(["건물", "건축물 2동 · 땅 전체 연면적 1,200㎡"]);
  });

  it("says what the register says of the whole site, and which building is an annex", () => {
    const site = { parking_count: 31, building_coverage_ratio: 0.01, floor_area_ratio: 199.988 };
    const one = { floor_area_m2: 700 };
    renderParcel(
      standing(
        [
          building(1, { ...one, approval_date: "2001-03-04", built_year: 2001 }),
          building(2, { ...one, purpose_name: "창고", is_annex: true, built_year: 1999 }),
        ],
        { site },
      ),
    );
    // The answer leaves the area out, so the buildings are not added up to it.
    expect(folds()[1]).toEqual(["건물", "건축물 2동"]);
    expect([beside("주차"), beside("건폐율"), beside("용적률"), beside("연면적")]).toEqual([
      "31대",
      "0.01%",
      "199.99%",
      undefined,
    ]);
    expect(screen.getByText(/2001\.03\.04 사용승인$/)).toBeTruthy();
    expect(screen.getByText(/^부속건축물 · .*1999년 사용승인$/)).toBeTruthy();
  });

  it("counts the parcel's buildings, and opens the one pressed", () => {
    renderParcel(
      standing([
        building(1, {
          purpose_name: "업무시설",
          structure_name: "철골철근콘크리트구조",
          stories: 5,
          below_ground_floors: 1,
        }),
        building(2, {
          purpose_name: "창고시설",
          structure_name: "일반철골구조",
          stories: 2,
          below_ground_floors: 0,
          unit_count: 3,
        }),
      ]),
    );
    expect(screen.getByText("업무시설")).toBeTruthy();
    expect(screen.getByText(/지상 5층 \/ 지하 1층/)).toBeTruthy();
    expect(screen.getByText(/지상 2층/)).toBeTruthy();
    expect(screen.queryByText(/지하 0층/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /창고시설/ }));
    expect(opened).toEqual([{ kind: "building", id: `${PLACE}-99999-2`, view: "summary" }]);
  });
});
