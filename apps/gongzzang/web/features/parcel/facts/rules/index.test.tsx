import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { anchors, PNU, parcel, renderParcel } from "@/tests/parcel-panel";

describe("a parcel's zones", () => {
  it("shows the source's zone names with 포함/저촉, and a 규제 anchor for them", async () => {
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
    await waitFor(() => expect(anchors()).toEqual(["토지", "규제"]));
  });

  it("lists the lane's zones for a parcel no map ever loaded, by family, with the layers not collected", async () => {
    // Acceptance: no map instance and no tile exist in this test; only the parcel
    // edge answers, with zones the Foundation computed for this PNU.
    const zone = (id: string, layerCode: string, layerName: string, zoneName: string) => ({
      zone_id: `${layerCode}:${id}`,
      layer_code: layerCode,
      layer_name: layerName,
      zone_code: "UQZ999",
      zone_name: zoneName,
      release_date: id === "A" ? "2026-06-09" : "2026-10-09",
    });
    const fetcher = vi.fn(async (url: string) =>
      url.endsWith(`/v1/parcels/regulation-zones/by-pnu/${PNU}`)
        ? Response.json({
            schema_version: "foundation-platform.parcel_regulation_zones_by_pnu.v1",
            schema_revision: 1,
            pnu: PNU,
            source: {
              table: "gold.parcel_regulation_zones",
              iceberg_snapshot_id: "999990000000000001",
            },
            regulation_zones: {
              zones: [
                zone("A", "D032", "시험층/개발제한구역", "개발제한구역"),
                zone("B", "D335", "시험층/공장설립제한지역", "공장설립제한지역"),
                zone("C", "D998", "시험층/목록 밖", "시험구역"),
              ],
            },
            zone_total: 5,
          })
        : new Response(null, { status: 404 }),
    );
    renderParcel(parcel(), { rules: undefined }, fetcher);
    await waitFor(() => expect(anchors()).toEqual(["토지", "규제"]));
    expect(screen.getByText("지도 규제 구역")).toBeTruthy();
    expect(screen.getByText("기준일 2026-10-09")).toBeTruthy();
    expect(screen.getByRole("heading", { level: 4, name: "개발제한구역" })).toBeTruthy();
    expect(screen.getByRole("heading", { level: 4, name: "공장입지 규제" })).toBeTruthy();
    expect(screen.getByRole("heading", { level: 4, name: "기타" })).toBeTruthy();
    expect(screen.getByText("시험층/공장설립제한지역")).toBeTruthy();
    expect(screen.getByText("외 2개 구역")).toBeTruthy();
    expect(screen.getByText("아직 준비 중인 구역: 보전·준보전산지·관리지역")).toBeTruthy();
  });

  it("leaves the map zones out when the lane has no document for the parcel", async () => {
    renderParcel(parcel({ zonings: [{ zone_code: "UQA122", zone_name: "제2종일반주거지역" }] }));
    await waitFor(() => expect(anchors()).toEqual(["토지", "규제"]));
    expect(screen.queryByText("지도 규제 구역")).toBeNull();
  });
});
