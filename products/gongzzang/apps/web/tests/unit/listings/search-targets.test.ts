import { describe, expect, it } from "vitest";
import { type LotHit, lotsFound, lotTarget, type NameHit, nameTarget } from "@/lib/search/data-api";

// Synthetic values only (public repository): the reserved PNU and coordinate namespaces.
const PNU = "9999910100100010000";
const COMPLEX_ID = "5f0c8a9e-1b2c-5d3e-8f4a-0b1c2d3e4f50";
const PLACE = "0a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d";
const lot = (over: Partial<LotHit> = {}): LotHit => ({
  pnu: PNU,
  place_id: PLACE,
  label: "l",
  matched: "exact",
  ...over,
});
const hit = (over: Partial<NameHit>): NameHit => ({
  name_id: "x:1",
  name: "n",
  display_name: "n",
  matched: "similar",
  ...over,
});

describe("search result targets", () => {
  it("opens a lot's parcel by its place, and tells the number it has", () => {
    const panel = { kind: "parcel", id: PLACE, view: "summary" };
    expect(lotTarget(lot())).toEqual({ panel, pnu: PNU });
    // The number of one that ended is not the number of the land now on its spot.
    expect(lotTarget(lot({ now_at: COMPLEX_ID }))).toEqual({ panel });
    expect(lotTarget(lot({ pnu: "123", place_id: "p1" }))).toBeNull();
  });

  it("finds the lots that ended only where another stands today", () => {
    const [gone, split] = [lot(), lot({ now_at: COMPLEX_ID })];
    const lots = [lot({ label: "standing" })];
    const found = { query: "l", groups: [], lots, ended_lots: [gone, split] };
    expect(lotsFound(found)).toEqual([...found.lots, split]);
  });

  it("opens a complex or a parcel, or moves the map", () => {
    expect(nameTarget(hit({ complex_id: COMPLEX_ID, place_id: "p1" }))).toEqual({
      panel: { kind: "complex", id: COMPLEX_ID, view: "summary" },
    });
    const at = { lat: 36.1235, lon: 127.1235 };
    expect(nameTarget(hit({ complex_id: COMPLEX_ID, ...at }))).toEqual({
      panel: { kind: "complex", id: COMPLEX_ID, view: "summary" },
      at,
    });
    expect(nameTarget(hit({ place_id: PLACE, lat: 36.1235, lon: 127.1235 }))).toEqual({
      panel: { kind: "parcel", id: PLACE, view: "summary" },
    });
    expect(nameTarget(hit({ lat: 36.1235, lon: 127.1235 }))).toEqual({
      focus: { lat: 36.1235, lon: 127.1235 },
    });
    expect(nameTarget(hit({ complex_id: "not-an-id" }))).toBeNull();
  });

  it("says what the register does of a factory whose place is not found", () => {
    const register = { address: null, complex_name: "가상단지", products: null };
    expect(nameTarget(hit({ place_id: null, lat: null, lon: null, register }))).toEqual({
      unplaced: { ...register, name: "n" },
    });
  });
});
