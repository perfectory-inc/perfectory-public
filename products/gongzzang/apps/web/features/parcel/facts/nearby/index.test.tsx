import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { anchors, parcel, renderParcel } from "@/tests/parcel-panel";

describe("what is near a parcel", () => {
  it("shows what is near the parcel with distances, and leaves out what the files lack", async () => {
    renderParcel(parcel(), {
      nearby: {
        airport: { name: "공항", distance_m: 12_345 },
        railway_station: null,
        subway_station: { name: "역", route_name: "1호선", distance_m: 850 },
        school: null,
        university: null,
        commercial_store_count: 42,
        highway_access_points: {
          total: 1,
          records: [{ route_name: "경부선", facility_name: "가IC" }],
        },
      },
    });
    expect(await screen.findByText("주변 시설")).toBeTruthy();
    expect(anchors()).toContain("주변");
    expect(screen.getByText("공항 · 12.3km")).toBeTruthy();
    expect(screen.getByText("역 · 1호선 · 850m")).toBeTruthy();
    expect(screen.getByText("주변 약 800m 권역 42곳")).toBeTruthy();
    expect(screen.getByText("경부선 가IC")).toBeTruthy();
    expect(screen.queryByText("철도역")).toBeNull();
  });
});
