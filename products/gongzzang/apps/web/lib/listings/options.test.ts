import { describe, expect, it } from "vitest";
import messages from "@/lib/i18n/messages/listings.ko.json";
import { optionRows } from "./options";

function label(key: string): string | null {
  const found = key
    .split(".")
    .reduce<unknown>(
      (node, part) => (node as Record<string, unknown> | undefined)?.[part],
      messages.listings,
    );
  return typeof found === "string" ? found : null;
}

describe("optionRows", () => {
  it("shows what was filled, in the words of the messages, and drops a yes/no its value already says", () => {
    const rows = optionRows(
      {
        directions: ["south", "southeast"],
        has_floor_height: true,
        floor_height_m: 8.5,
        has_parking: true,
        parking_outdoor: 12,
        parking_indoor: 0,
        has_elevator: true,
        has_clean_room: false,
        contract_power_kw: 1500,
        hoist_cranes: [{ lifting_type: "crane", capacity_ton: 10 }],
        has_hoist_crane: true,
        sewage_treatment_methods: ["septic_tank"],
        wastewater_treatment_self: true,
        wastewater_treatment_self_capacity_ton: 3,
        industry_codes: [],
        not_in_the_contract: 1,
      },
      label,
      "예",
    );
    expect(rows).toEqual([
      ["주된 출입구 기준 방향", "남, 남동"],
      ["층고 (m)", "8.5"],
      ["옥외 주차 (대)", "12"],
      ["엘리베이터", "예"],
      ["계약 전력 (kW)", "1,500"],
      ["호이스트·크레인", "크레인 10t"],
      ["오수 처리 방식", "정화조"],
      ["폐수 자체 처리량 (톤)", "3"],
    ]);
  });

  it("has no rows for no options", () => {
    expect(optionRows(null, label, "예")).toEqual([]);
  });
});
