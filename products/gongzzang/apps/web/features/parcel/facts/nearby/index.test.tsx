import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folds, PNU, parcel, renderParcel } from "@/tests/parcel-panel";

const GATES = { total: 1, records: [{ route_name: "경부선", facility_name: "가IC" }] };

describe("what is near a parcel", () => {
  it("asks it of the parcel's place, and leaves out what the files lack", async () => {
    const asked: string[] = [];
    renderParcel(parcel(), { nearby: undefined }, async (url) => {
      asked.push(url);
      if (url.includes("/v1/places:lookup")) return Response.json({ place_id: "p_0012" });
      if (!url.endsWith("/v1/places/p_0012/nearby")) return new Response(null, { status: 404 });
      return Response.json({
        located: true,
        nearest: [
          { kind: "airport", name: "공항", distance_m: 12_345 },
          { kind: "subway_station", name: "역", detail: "1호선", distance_m: 850 },
        ],
        store_count: 42,
        highway_access_points: GATES,
      });
    });
    await expect
      .poll(() => folds().at(-1))
      .toEqual(["주변", "도시철도역 850m · 고속도로 출입시설 1곳"]);
    expect(asked.some((url) => url.endsWith(`/v1/places:lookup?pnu=${PNU}`))).toBe(true);
    expect(screen.getByText("공항 · 12.3km")).toBeTruthy();
    expect(screen.getByText("역 · 1호선 · 850m")).toBeTruthy();
    expect(screen.getByText("주변 약 800m 권역 42곳")).toBeTruthy();
    expect(screen.getByText("경부선 가IC")).toBeTruthy();
    expect(screen.queryByText("철도역")).toBeNull();
  });

  it("says it does not know where the parcel is, not that nothing is near", () => {
    renderParcel(parcel(), {
      nearby: { located: false, nearest: [], store_count: null, highway_access_points: GATES },
    });
    expect(screen.getByText("이 땅의 위치를 아직 몰라 거리를 잴 수 없어요")).toBeTruthy();
    expect(screen.getByText("경부선 가IC")).toBeTruthy();
    expect(screen.queryByText("상가(상권)")).toBeNull();
  });

  it("names itself among what could not be read when the copy does not answer", async () => {
    renderParcel(parcel(), { nearby: undefined }, async () => new Response(null, { status: 503 }));
    expect(await screen.findByText("불러오지 못한 것이 있어요")).toBeVisible();
    expect(screen.getByText(/주변/)).toBeVisible();
  });
});
