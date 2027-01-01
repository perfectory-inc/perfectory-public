import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folded, renderParcel } from "@/tests/parcel-panel";
import { parcel } from "@/tests/parcels";

describe("a parcel's energy", () => {
  it("shows the 지번's monthly 전기 in kWh and 가스 as the source's 사용량, a missing month as -", () => {
    renderParcel(
      parcel({
        energy: {
          months: [
            { use_ym: "2099-08", electricity_usage: 1234.5, gas_usage: 12 },
            { use_ym: "2099-07", electricity_usage: 900, gas_usage: null },
          ],
          gas_last_used_month: "2099-08",
        },
      }),
    );
    expect(screen.getByText("건물 에너지 사용량")).toBeTruthy();
    expect(folded()).toContain("전기 · 가스");
    expect(screen.getByText("전기 사용량(kWh)")).toBeTruthy();
    expect(screen.getByText("건축HUB 건물에너지 · 2099.08 사용분까지")).toBeTruthy();
    const july = screen.getByText("2099.07").closest("tr");
    expect(july?.textContent).toContain("900");
    expect(july?.textContent).toContain("-");
    expect(screen.getByText("2099.08").closest("tr")?.textContent).toContain("1,234.5");
    expect(screen.getByText(/산업·수송·발전·열병합·충전용/)).toBeTruthy();
  });

  it("shows 인입 가능성 from the 가스 사용량 and 도로접면, without a source note", () => {
    renderParcel(
      parcel({
        characteristics: { road_contact: "세로한면(가)" },
        energy: {
          months: [
            { use_ym: "2099-08", electricity_usage: 10 },
            { use_ym: "2099-07", electricity_usage: 10, gas_usage: 3 },
          ],
          gas_last_used_month: "2099-07",
        },
      }),
    );
    const gas = screen.getByText("사용 실적 있음 · 2099.07 사용분");
    expect(folded()).toContain("전기 · 가스");
    const group = screen.getByText("인입 가능성").closest("section") as HTMLElement;
    expect(group.contains(gas)).toBe(true);
    expect(within(group).getByText("세로한면(가)")).toBeTruthy();
    expect(group.textContent).not.toContain("건축HUB");
  });

  it("shows neither for a parcel nothing is known of", () => {
    renderParcel(parcel());
    expect(screen.queryByText("건물 에너지 사용량")).toBeNull();
    expect(screen.queryByText("인입 가능성")).toBeNull();
    expect(folded()).not.toContain("전기 · 가스");
  });
});
