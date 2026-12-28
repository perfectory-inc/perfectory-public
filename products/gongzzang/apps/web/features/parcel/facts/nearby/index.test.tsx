import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folds, PNU, parcel, renderParcel, unfold } from "@/tests/parcel-panel";
import { press } from "@/tests/show";

const GATES = {
  total: 21,
  records: [
    { route_name: "경부선", facility_name: "가JCT" },
    { route_name: "경부선", facility_name: "나IC" },
    { route_name: "영동선", facility_name: "가JCT" },
  ],
};
const on = (route: string) => screen.getByText(route).nextElementSibling?.textContent;

describe("what is near a parcel", () => {
  it("asks it of the parcel's place, and leaves out what the files lack", async () => {
    const asked: string[] = [];
    renderParcel(parcel(), { nearby: undefined }, async (url) => {
      asked.push(url);
      if (url.includes("/v1/places:lookup")) return Response.json({ place_id: "p_0012" });
      const reach = /\/v1\/places\/p_0012\/nearby(?:\?store_reach_m=(\d+))?$/.exec(url);
      if (!reach) return new Response(null, { status: 404 });
      return Response.json({
        located: true,
        nearest: [
          { kind: "airport", name: "공항", distance_m: 12_345 },
          { kind: "railway_station", name: "먼역", distance_m: 14_200 },
          { kind: "subway_station", name: "역", detail: "1호선", distance_m: 850 },
        ],
        stores:
          reach[1] === "1250"
            ? [{ reach_m: Number(reach[1]), count: 77 }]
            : [
                { reach_m: 500, count: 42 },
                { reach_m: 1000, count: 1234 },
              ],
        highway_access_points: GATES,
      });
    });
    await expect.poll(() => folds().at(-1)).toEqual(["주변", "역 850m · 고속도로 출입시설 21곳"]);
    expect(screen.getByText("공항 · 12.3km")).toBeTruthy();
    expect(screen.getByText("역 · 1호선 · 850m")).toBeTruthy();
    expect(screen.getByText("반경 500m 상가 42곳")).toBeTruthy();
    expect([on("경부선"), on("영동선")]).toEqual(["가JCT · 나IC", "가JCT"]);
    expect(screen.getByText("3곳만 보임 · 전체 21곳")).toBeTruthy();
    expect(screen.queryByText("대학")).toBeNull();

    unfold("주변");
    fireEvent.click(screen.getByRole("radio", { name: "1km" }));
    expect(screen.getByText("반경 1km 상가 1,234곳")).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: "직접 정하기" }));
    expect(screen.queryByText(/상가 .*곳/)).toBeNull();
    const reach = screen.getByRole("textbox", { name: "반경" });
    fireEvent.change(reach, { target: { value: "3001" } });
    press("보기");
    expect(screen.getByText("1m부터 3,000m까지 적어 주세요")).toBeVisible();
    fireEvent.change(reach, { target: { value: "1250" } });
    press("보기");
    expect(await screen.findByText("반경 1,250m 상가 77곳")).toBeVisible();
    expect(screen.getByText("이 땅에서 직선거리로 세었어요.")).toBeVisible();
    expect(asked.filter((url) => url.includes("store_reach_m"))).toHaveLength(1);
    // The place is found once, for the panel and all it asks.
    const lookups = asked.filter((url) => url.includes("/v1/places:"));
    expect(lookups).toEqual([expect.stringMatching(new RegExp(`/v1/places:lookup\\?pnu=${PNU}$`))]);
    // An answer without the distance asked for is no count of it.
    fireEvent.change(reach, { target: { value: "700" } });
    press("보기");
    expect(await screen.findByText(/^상가 수를 불러오지 못했어요/)).toBeVisible();
    expect(screen.queryByText(/상가 .*곳/)).toBeNull();
  });

  it("says it does not know where the parcel is, not that nothing is near", () => {
    renderParcel(parcel(), {
      nearby: { located: false, nearest: [], stores: [], highway_access_points: GATES },
    });
    expect(screen.getByText("이 땅의 위치를 아직 몰라 거리를 잴 수 없어요")).toBeTruthy();
    expect([on("경부선"), on("영동선")]).toEqual(["가JCT · 나IC", "가JCT"]);
    expect(screen.queryByText("주변 상가")).toBeNull();
  });

  it("names itself among what could not be read when the copy does not answer", async () => {
    renderParcel(parcel(), { nearby: undefined }, async () => new Response(null, { status: 503 }));
    expect(await screen.findByText("불러오지 못한 것이 있어요")).toBeVisible();
    expect(screen.getByText(/주변/)).toBeVisible();
  });
});
