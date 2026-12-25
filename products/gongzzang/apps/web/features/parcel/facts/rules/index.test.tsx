import { cleanup, fireEvent, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folds, parcel, renderParcel, unfold } from "@/tests/parcel-panel";

describe("a parcel's zones", () => {
  it("shows the source's zone names with 포함/저촉, and counts what is beside them", () => {
    renderParcel(
      parcel({
        zonings: [
          { zone_code: "UQA122", zone_name: "제2종일반주거지역", inclusion_code: "1" },
          { zone_code: "UQA220", zone_name: "일반상업지역", inclusion_code: "2" },
        ],
      }),
    );
    expect(screen.getAllByText("제2종일반주거지역").length).toBeGreaterThan(0);
    expect(screen.getByText("저촉")).toBeTruthy();
    expect(folds().at(-1)).toEqual(["규제", "나머지 규제는 준비 중이에요"]);
  });

  const line = (zone_name: string, inclusion_code: string, remark: string | null = null) => ({
    zone_code: `Z${zone_name}`,
    zone_name,
    inclusion_code,
    remark,
  });

  it("shows every official line in the source's words, the ninth on once asked", () => {
    const names = Array.from({ length: 9 }, (_, at) => `시험구역${at}`);
    renderParcel(
      parcel({
        regulations: [
          line("가축사육제한구역", "1", "전부제한구역"),
          line("도로구역", "3"),
          ...names.map((name) => line(name, "1")),
        ],
      }),
    );
    expect(screen.getByText("전부제한구역")).toBeTruthy();
    expect(screen.queryByText("시험구역8")).toBeNull();
    unfold("규제");
    fireEvent.click(screen.getByRole("button", { name: "3개 더 보기" }));
    for (const name of [...names, "도로구역"]) expect(screen.getByText(name)).toBeTruthy();
    expect(screen.getAllByText("접함")).toHaveLength(1);
  });

  it("tells a parcel the data has not reached from one it says nothing more of", () => {
    renderParcel(parcel({ regulations: null }));
    expect(folds().at(-1)?.[1]).toBe("아직 받은 자료가 없어요");
    cleanup();
    renderParcel(parcel({ regulations: [] }));
    expect(screen.getByText("용도지역 말고 다른 규제는 자료에 없어요")).toBeTruthy();
    cleanup();
    // A document baked before it carried them says neither.
    renderParcel(parcel({ zonings: [{ zone_code: "UQA122", zone_name: "제2종일반주거지역" }] }));
    expect(folds().at(-1)?.[1]).toBe("나머지 규제는 준비 중이에요");
    expect(screen.queryByText("아직 받은 자료가 없어요")).toBeNull();
  });

  it("says the day the data is reflected through once, and none it was not told", () => {
    const zonings = [{ zone_code: "UQA122", zone_name: "제2종일반주거지역" }];
    const document = parcel({ zonings, regulations: [line("도로구역", "3")] });
    renderParcel({ ...document, through: { land_use_plan: "2026-12-09" } });
    expect(screen.getAllByText(/2026\.12\.09 자료까지 반영/)).toHaveLength(1);
    cleanup();
    renderParcel(document);
    expect(screen.queryByText(/자료까지 반영/)).toBeNull();
  });
});
