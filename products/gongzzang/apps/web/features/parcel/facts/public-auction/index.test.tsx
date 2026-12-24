import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { categories, parcel, renderParcel } from "@/tests/parcel-panel";

describe("a parcel's public auctions", () => {
  it("adds 공매 with its count when the parcel has public auctions", async () => {
    renderParcel(parcel(), {
      publicAuction: [{ item_name: "테스트 물건" }, { item_name: "테스트 물건" }],
    });
    await screen.findByRole("navigation", { name: "필지 정보 갈래" });
    expect(categories()).toEqual(["필지정보", "공매 2"]);
  });
});
