// apps/web/lib/panel/codec.test.ts
import { describe, expect, it } from "vitest";
import { addressOf, g1Codec, isMap, landOf, ParseError, stackAt } from "./codec";
import type { PanelStack } from "./types";

describe("a listing's own address", () => {
  const listing = {
    kind: "listing",
    id: "0193b1e2-7c4a-7d3e-8f21-9a0b1c2d3e4f",
    view: "summary",
  } as const;
  const parcel = { kind: "parcel", id: "9999900501107370000", view: "summary" } as const;
  const own = `/listings/${listing.id}`;
  const of = (...entries: PanelStack["entries"]): PanelStack => ({ v: 1, entries });

  it("is the map with the listing open on it", () => {
    expect(isMap(own)).toBe(true);
    expect(stackAt(own, null)).toEqual(of(listing));
  });

  it.each(["/listings/new", "/listings/abc", `${own}/edit`, `/me${own}`])("is not %s", (path) => {
    expect(isMap(path)).toBe(false);
    expect(stackAt(path, null)).toEqual(of());
  });

  it("is where one listing alone on the map stands, and more than it or none do not", () => {
    const at = (pathname: string) => ({ pathname, search: "?sort=price_asc" });
    expect(addressOf(at("/listings"), of(listing))).toBe(`${own}?sort=price_asc`);
    expect(addressOf(at(own), of(listing, parcel))).toBe(
      `/listings?sort=price_asc&p=listing%3A${listing.id}.summary%3Eparcel%3A${parcel.id}.summary`,
    );
    expect(addressOf(at(own), of())).toBe("/listings?sort=price_asc");
    // Beside another screen it is a panel of that screen.
    expect(addressOf({ pathname: "/me/bookmarks", search: "" }, of(listing))).toBe(
      `/me/bookmarks?p=listing%3A${listing.id}.summary`,
    );
  });
});

describe("g1Codec", () => {
  it("serializes single parcel.summary entry", () => {
    const stack: PanelStack = {
      v: 1,
      entries: [{ kind: "parcel", id: "9999900501107370000", view: "summary" }],
    };
    expect(g1Codec.serialize(stack)).toBe("parcel:9999900501107370000.summary");
  });

  it("serializes 2-entry chain with > separator", () => {
    const stack: PanelStack = {
      v: 1,
      entries: [
        { kind: "parcel", id: "9999900501107370000", view: "summary" },
        { kind: "listing", id: "0193b1e2-7c4a-7d3e-8f21-9a0b1c2d3e4f", view: "summary" },
      ],
    };
    expect(g1Codec.serialize(stack)).toBe(
      "parcel:9999900501107370000.summary>listing:0193b1e2-7c4a-7d3e-8f21-9a0b1c2d3e4f.summary",
    );
  });

  it("takes a 동 by its eight digits, and by no other number", () => {
    expect(g1Codec.deserialize("town:99999005.summary")).toEqual({
      ok: true,
      value: { v: 1, entries: [{ kind: "town", id: "99999005", view: "summary" }] },
    });
    expect(g1Codec.deserialize("town:9999900500.summary").ok).toBe(false);
  });

  it("serializes empty stack to empty string", () => {
    expect(g1Codec.serialize({ v: 1, entries: [] })).toBe("");
  });

  it("round-trips a 2-entry stack", () => {
    const s =
      "parcel:9999900501107370000.summary>listing:0193b1e2-7c4a-7d3e-8f21-9a0b1c2d3e4f.summary";
    const parsed = g1Codec.deserialize(s);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) expect(g1Codec.serialize(parsed.value)).toBe(s);
  });

  it("rejects unknown kind", () => {
    const r = g1Codec.deserialize("alien:abc.summary");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toBe(ParseError.UnknownKind);
  });

  it("rejects unknown view for parcel", () => {
    const r = g1Codec.deserialize("parcel:9999900501107370000.alienView");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toBe(ParseError.UnknownView);
  });

  it.each(["buildings", "floors", "listings"])(
    "opens the parcel for its earlier %s view",
    (view) => {
      const r = g1Codec.deserialize(`parcel:9999900501107370000.${view}`);
      expect(r.ok).toBe(true);
      if (r.ok) expect(r.value.entries[0]).toMatchObject({ kind: "parcel", view: "summary" });
    },
  );

  it("rejects PNU pattern violation", () => {
    const r = g1Codec.deserialize("parcel:notapnu.summary");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toBe(ParseError.IdPatternViolation);
  });

  it.each(["9999900501107370000", "0a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d"])(
    "names a parcel, its building and its sale by a number or by its place: %s",
    (name) => {
      const building = "00000000-0000-8000-8000-000000000003";
      const s = `parcel:${name}.trades>building:${name}-${building}.summary>sale:${name}-onbid-1-2.summary`;
      const parsed = g1Codec.deserialize(s);
      expect(parsed.ok && g1Codec.serialize(parsed.value)).toBe(s);
    },
  );

  it.each([
    ["building:%-loose.summary", true],
    ["sale:%-court-1-2.summary", true],
    ["complex:0a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d.summary>sale:%-court-1-2.summary", false],
    ["listing:0193b1e2-7c4a-7d3e-8f21-9a0b1c2d3e4f.summary", false],
  ])("knows the land of %s: %s", (address, known) => {
    const name = "9999900501107370000";
    const parsed = g1Codec.deserialize(address.replaceAll("%", name));
    expect(parsed.ok && landOf(parsed.value)).toBe(known ? name : undefined);
  });

  it.each(["parcel:%.summary", "building:%-loose.summary"])(
    "rejects an id of another registry in %s",
    (entry) => {
      const r = g1Codec.deserialize(entry.replaceAll("%", "01a0136d-2b3c-7e61-8f90-a1b2c3d4e5f6"));
      expect(r).toEqual({ ok: false, error: ParseError.IdPatternViolation });
    },
  );

  it("rejects UUID listing ids because Listing ids are lst-prefixed ULIDs", () => {
    const r = g1Codec.deserialize("listing:aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.summary");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toBe(ParseError.IdPatternViolation);
  });

  it("rejects malformed entry (missing dot)", () => {
    const r = g1Codec.deserialize("parcel:9999900501107370000");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toBe(ParseError.Malformed);
  });

  it("rejects depth > PANEL_DEPTH_MAX", () => {
    const long = Array.from({ length: 9 }, () => "parcel:9999900501107370000.summary").join(">");
    const r = g1Codec.deserialize(long);
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toBe(ParseError.DepthExceeded);
  });

  it("treats empty string as empty stack (length-0)", () => {
    // empty string is a valid empty stack — caller decides which
    const r = g1Codec.deserialize("");
    expect(r.ok).toBe(true);
    if (r.ok) expect(r.value.entries).toHaveLength(0);
  });

  it("round-trips a complex summary entry", () => {
    const s = "complex:7df3859c-1e0a-51fa-8b7d-9a1c2e3f4a5b.summary";
    const parsed = g1Codec.deserialize(s);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.entries[0]).toMatchObject({ kind: "complex", view: "summary" });
      expect(g1Codec.serialize(parsed.value)).toBe(s);
    }
  });

  it("rejects a Catalog complex id in the complex slot", () => {
    // `01a0136d-…-7e61-…` is what `Uuid::now_v7()` mints for `catalog.industrial_complex.id`. It
    // names a real complex — a different identity of it — and is not what the tile publishes, so a
    // URL carrying it must fail here rather than resolve to nothing at fetch time.
    const r = g1Codec.deserialize("complex:01a0136d-2b3c-7e61-8f90-a1b2c3d4e5f6.summary");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toBe(ParseError.IdPatternViolation);
  });

  it("rejects an uppercase complex id", () => {
    const r = g1Codec.deserialize("complex:7DF3859C-1E0A-51FA-8B7D-9A1C2E3F4A5B.summary");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toBe(ParseError.IdPatternViolation);
  });
});
