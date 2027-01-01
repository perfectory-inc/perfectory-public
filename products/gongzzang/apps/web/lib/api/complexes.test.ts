import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { areaOf, complexesQuery, complexQuery } from "./complexes";

vi.mock("@/lib/public-env", () => ({
  env: { NEXT_PUBLIC_PLATFORM_API_BASE_URL: "https://api.example.test" },
}));

const ID = "0196e7e0-3c20-5000-8000-000000000001";
const line = { complex_id: ID, official_complex_code: "999901", name: "합성일반산업단지" };

afterEach(() => vi.unstubAllGlobals());

describe("the complexes of the data API", () => {
  it("reads one without reading the list of them all", async () => {
    const asked: string[] = [];
    vi.stubGlobal("fetch", async (url: URL) => {
      asked.push(String(url));
      return Response.json(line);
    });
    expect(await new QueryClient().fetchQuery(complexQuery(ID))).toEqual(line);
    expect(asked).toEqual([`https://api.example.test/v1/complexes/${ID}`]);
  });

  it("reads one nobody knows as none, and one that could not be read as a failure", async () => {
    vi.stubGlobal("fetch", async () => new Response(null, { status: 404 }));
    expect(await new QueryClient().fetchQuery(complexQuery(ID))).toBeNull();
    vi.stubGlobal("fetch", async () => new Response(null, { status: 503 }));
    await expect(new QueryClient().fetchQuery(complexQuery(ID))).rejects.toThrow();
  });

  it("reads the lines of the list", async () => {
    vi.stubGlobal("fetch", async () => Response.json({ complexes: [line] }));
    expect(await new QueryClient().fetchQuery(complexesQuery)).toEqual([line]);
  });
});

describe("areaOf", () => {
  it("rounds decimal text and keeps an unstated area null", () => {
    expect(areaOf({ official_area_sqm: "1234.50" })).toBe(1235);
    expect(areaOf({ official_area_sqm: null })).toBeNull();
    expect(areaOf({ official_area_sqm: " " })).toBeNull();
  });
});
