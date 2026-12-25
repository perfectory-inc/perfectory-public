import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { parcel, renderParcel } from "@/tests/parcel-panel";

describe("parcel panel header", () => {
  it("names the legal dong from the document and spells the lot from the PNU", () => {
    renderParcel(parcel({ legal_dong: { name: "가가시 나나구 다다동", lowest_name: "다다동" } }));
    expect(screen.getByText("가가시 나나구 다다동")).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe("다다동 12-3");
  });

  it("leaves out the dong the document does not name, and never shows its code", () => {
    renderParcel(parcel());
    const heading = screen.getByRole("heading", { level: 2 });
    expect(heading.textContent).toBe("12-3");
    expect(heading.parentElement?.textContent).toBe("12-3");
  });
});

describe("parcel panel categories", () => {
  it("shows no category bar while 필지정보 is the only category", async () => {
    renderParcel(parcel());
    await waitFor(() => expect(screen.getByText("12-3")).toBeTruthy());
    expect(screen.queryByRole("navigation", { name: "필지 정보 갈래" })).toBeNull();
  });
});
