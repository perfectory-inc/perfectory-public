import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { parcel, renderParcel } from "@/tests/parcel-panel";

describe("a parcel's land", () => {
  it("never shows a code where the source's name is missing", () => {
    renderParcel(parcel({ forest_ledger: { ownership_kind: "06", co_owner_count: 2 } }));
    expect(screen.queryByText("06")).toBeNull();
    expect(screen.getByText("2인")).toBeTruthy();
  });

  it("shows the 토지소유 lane's owners in the source's words instead of the forest ledger", async () => {
    renderParcel(
      parcel({ forest_ledger: { ownership_kind_name: "임야소유", co_owner_count: 9 } }),
      {
        land: {
          owners: [
            {
              co_owner_serial_no: "000001",
              ownership_kind_name: "법인",
              residence_kind_name: "관외",
              ownership_change_reason: "소유권이전",
              ownership_changed_on: "2019-11-26",
            },
            {
              co_owner_serial_no: "000002",
              ownership_kind_name: "법인",
              residence_kind_name: "관외",
              ownership_change_reason: "소유권이전",
              ownership_changed_on: "2024-01-02",
            },
          ],
          unit_owner_total: 0,
          unit_owner_kinds: [],
          base_year_month: "2024-12",
          ownerTotal: 2,
        },
      },
    );
    expect(await screen.findByText("법인 2")).toBeTruthy();
    expect(screen.getByText("2024-01-02 소유권이전")).toBeTruthy();
    expect(screen.getByText("토지소유정보 · 2024-12 기준")).toBeTruthy();
    expect(screen.queryByText("임야소유")).toBeNull();
  });
});
