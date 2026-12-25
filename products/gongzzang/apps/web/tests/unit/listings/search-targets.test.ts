import { describe, expect, it } from "vitest";
import { lotTarget, type NameHit, nameTarget, placeTarget } from "@/lib/search/data-api";

// Synthetic values only (public repository): the reserved PNU and coordinate namespaces.
const PNU = "9999910100100010000";
const COMPLEX_ID = "5f0c8a9e-1b2c-5d3e-8f4a-0b1c2d3e4f50";
const hit = (over: Partial<NameHit>): NameHit => ({
  name_id: "x:1",
  name: "n",
  display_name: "n",
  ...over,
});

describe("search result targets", () => {
  it("opens a lot's parcel", () => {
    expect(lotTarget({ pnu: PNU, place_id: "p1", label: "l", matched: "exact" })).toEqual({
      panel: { kind: "parcel", id: PNU, view: "summary" },
    });
    expect(lotTarget({ pnu: "123", place_id: "p1", label: "l", matched: "exact" })).toBeNull();
  });

  it("opens a complex, reads a place, or moves the map", () => {
    expect(nameTarget(hit({ complex_id: COMPLEX_ID, place_id: "p1" }))).toEqual({
      panel: { kind: "complex", id: COMPLEX_ID, view: "summary" },
    });
    const at = { lat: 36.1235, lon: 127.1235 };
    expect(nameTarget(hit({ complex_id: COMPLEX_ID, ...at }))).toEqual({
      panel: { kind: "complex", id: COMPLEX_ID, view: "summary" },
      at,
    });
    expect(nameTarget(hit({ place_id: "p1", lat: 36.1235, lon: 127.1235 }))).toEqual({
      place: "p1",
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

  it("opens a place's current parcel only", () => {
    const place = { place_id: "p1", unit: "parcel", scope: "99", status: "current", history: [] };
    expect(placeTarget({ ...place, current_code: PNU })).toEqual({
      panel: { kind: "parcel", id: PNU, view: "summary" },
    });
    expect(placeTarget({ ...place, current_code: null })).toBeNull();
  });
});
