import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { Shell } from "@/parts/shell";

it("skips the menu to the name of what is open", () => {
  render(
    <Shell
      name="앱"
      skip="건너뛰기"
      brand={null}
      search={null}
      searchOnPhone={false}
      account={null}
      nav={<a href="/map">지도</a>}
      tabs={null}
      tabsOnPhone={false}
    >
      <h2>내 매물</h2>
    </Shell>,
  );
  fireEvent.click(screen.getByRole("button", { name: "건너뛰기" }));
  expect(document.activeElement).toBe(screen.getByRole("heading", { name: "내 매물" }));
});
