import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { anchors, parcel, renderParcel } from "@/tests/parcel-panel";

describe("a parcel's energy", () => {
  it("shows the 지번's monthly 전기 in kWh and 가스 as the source's 사용량, a missing month as -", async () => {
    renderParcel(parcel(), {
      energy: {
        months: [
          {
            use_ym: "209908",
            electricity_usage: 1234.5,
            electricity_rows: 2,
            gas_usage: 12,
            gas_rows: 1,
          },
          {
            use_ym: "209907",
            electricity_usage: 900,
            electricity_rows: 1,
            gas_usage: null,
            gas_rows: 0,
          },
        ],
        electricity_unit: "kWh",
        latest_use_ym: "209908",
      },
    });
    expect(await screen.findByText("건물 에너지 사용량")).toBeTruthy();
    expect(anchors()).toContain("에너지");
    expect(screen.getByText("전기 사용량(kWh)")).toBeTruthy();
    expect(screen.getByText("건축HUB 건물에너지 · 2099.08 사용분까지")).toBeTruthy();
    const july = screen.getByText("2099.07").closest("tr");
    expect(july?.textContent).toContain("900");
    expect(july?.textContent).toContain("-");
    expect(screen.getByText("2099.08").closest("tr")?.textContent).toContain("1,234.5");
    expect(screen.getByText(/산업·수송·발전·열병합·충전용/)).toBeTruthy();
  });

  it("shows no 에너지 anchor for a parcel without a usage document", async () => {
    renderParcel(parcel());
    // The lane's read settles (null: no document) before the sections are counted.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByText("건물 에너지 사용량")).toBeNull();
    expect(anchors()).not.toContain("에너지");
  });

  it("shows 인입 가능성 from the 가스 사용량 and 도로접면, without a source note", async () => {
    renderParcel(parcel({ characteristics: { road_contact: "세로한면(가)" } }), {
      energy: {
        months: [
          {
            use_ym: "209908",
            electricity_usage: 10,
            electricity_rows: 1,
            gas_usage: null,
            gas_rows: 0,
          },
          {
            use_ym: "209907",
            electricity_usage: 10,
            electricity_rows: 1,
            gas_usage: 3,
            gas_rows: 1,
          },
        ],
        electricity_unit: "kWh",
        latest_use_ym: "209908",
      },
    });
    // The energy read settles after the parcel's own 도로접면 is shown.
    const gas = await screen.findByText("사용 실적 있음 · 2099.07 사용분");
    expect(anchors()).toContain("인입 가능성");
    const group = screen.getByRole("heading", { name: "인입 가능성" }).parentElement as HTMLElement;
    expect(group.contains(gas)).toBe(true);
    expect(within(group).getByText("세로한면(가)")).toBeTruthy();
    expect(group.textContent).not.toContain("건축HUB");
  });

  it("shows no 인입 가능성 for a parcel with neither a 가스 사용량 nor a 도로접면", async () => {
    renderParcel(parcel());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByText("인입 가능성")).toBeNull();
  });
});
