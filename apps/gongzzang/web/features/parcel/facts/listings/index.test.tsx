import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { categories, parcel, renderParcel } from "@/tests/parcel-panel";

describe("a parcel's listings", () => {
  it("adds 매물 with its count when the parcel has listings", async () => {
    renderParcel(parcel(), {
      listings: { items: [{}, {}, {}], next_page_token: null },
    });
    await screen.findByRole("navigation", { name: "필지 정보 갈래" });
    expect(categories()).toEqual(["필지정보", "매물 3"]);
  });
});
