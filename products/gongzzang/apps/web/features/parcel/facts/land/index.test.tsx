import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { Parcel } from "@/lib/parcels/parcel";
import { renderParcel } from "@/tests/parcel-panel";
import { editionOf, parcel } from "@/tests/parcels";

const owners = {
  owner_kinds: [{ name: "법인", count: 2 }],
  owner_total: 2,
  latest_change: { changed_on: "2024-01-02", reason: "소유권이전" },
  unit_owner_total: 0,
};

describe("a parcel's land", () => {
  it("says the 토지소유 file's owners in the source's words, and the month they are of", () => {
    renderParcel(parcel({ ownership: owners }), { edition: editionOf({ ownership: "2024-12" }) });
    expect(screen.getByText("법인 2")).toBeTruthy();
    expect(screen.getByText("2024.01.02 소유권이전")).toBeTruthy();
    expect(screen.getByText("토지소유정보 · 2024.12 기준")).toBeTruthy();
  });

  it("says the register's own where that file has none, and never a code where a name is missing", () => {
    const land = parcel({
      ownership: { owner_kinds: [{ name: null, count: 2 }], owner_total: 2, unit_owner_total: 0 },
    });
    const ledger: Parcel = {
      ...land,
      sections: {
        ...land.sections,
        ownership: { ...land.sections.ownership, source: "ledger" },
      } as Parcel["sections"],
    };
    renderParcel(ledger);
    expect(screen.getByText("2인")).toBeTruthy();
    expect(screen.queryByText(/토지소유정보/)).toBeNull();
  });
});
