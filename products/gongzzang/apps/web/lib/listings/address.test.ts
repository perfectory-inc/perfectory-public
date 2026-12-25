import { describe, expect, it } from "vitest";
import { type Find, readFind, writeFind } from "./address";

const read = (query: string) => readFind(new URLSearchParams(query));
const NOTHING: Find = { filters: {}, sort: "newest", layer: "listing", spot: null };

describe("the address of the find screen", () => {
  it("says the conditions by the contract's own names", () => {
    const said = read(
      "deal_type=sale&category=factory,warehouse&sale_price_krw=100000000..&floor_area_m2=..1000&price_negotiable=true&sort=price_asc&layer=complex&map=36.123,127.123,14",
    );
    expect(said).toEqual({
      filters: {
        deal_type: ["sale"],
        category: ["factory", "warehouse"],
        sale_price_krw: [100_000_000, undefined],
        floor_area_m2: [undefined, 1000],
        price_negotiable: true,
      },
      sort: "price_asc",
      layer: "complex",
      spot: { lat: 36.123, lon: 127.123, zoom: 14 },
    });
  });

  it("drops what it does not know, and what does not fit", () => {
    expect(
      read("color=red&category=castle&sale_price_krw=many..&sort=random&layer=sea&map=here"),
    ).toEqual(NOTHING);
    expect(read("map=99,127,14").spot).toBeNull();
    expect(read("sale_price_krw=..").filters).toEqual({});
    expect(read("category=factory,castle").filters).toEqual({ category: ["factory"] });
  });

  it("writes a change over the rest, and reads back what it wrote", () => {
    const now = new URLSearchParams(
      "p=parcel:9999900501107370000.summary&category=land&map=36.123,127.123,9",
    );
    const filters = {
      deal_type: ["lease"],
      deposit_krw: [undefined, 50_000_000],
    } as Find["filters"];
    const next = new URLSearchParams(writeFind(now, { filters, sort: "area_desc" }));
    expect(next.get("p")).toBe("parcel:9999900501107370000.summary");
    expect(readFind(next)).toEqual({
      ...NOTHING,
      filters,
      sort: "area_desc",
      spot: { lat: 36.123, lon: 127.123, zoom: 9 },
    });
    // What is so without saying is not said.
    const plain = writeFind(new URLSearchParams("sort=area_desc&category=land"), NOTHING);
    expect(String(plain)).not.toMatch(/sort|category|layer/);
  });
});
