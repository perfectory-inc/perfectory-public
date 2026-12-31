import { fireEvent, render, screen } from "@testing-library/react";
import { renderToString } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { SignedInProvider } from "@/lib/session/signed-in";
import { Shell } from "@/parts/shell";
import { AppShell } from "@/screens/frame/app-shell";
import { MemberProvider } from "@/screens/frame/member";
import { framed, words } from "../../show";

vi.mock("next/navigation", () => ({
  usePathname: () => "/me",
  useSearchParams: () => new URLSearchParams(),
  useRouter: () => ({}),
}));

it("draws the menu of an office from the first when the page came with whose it is", () => {
  const office = { organization: { kind: "brokerage", standing: "open" }, role: "broker", can: [] };
  const drawn = renderToString(
    framed(
      <SignedInProvider signedIn>
        <MemberProvider
          membership={null}
          belongings={{ data: [office] as never, updatedAt: Date.now() }}
        >
          <AppShell name={null} phone={false}>
            {null}
          </AppShell>
        </MemberProvider>
      </SignedInProvider>,
    ),
  );
  expect(drawn).toContain(words.frame.nav.leads);
  expect(drawn).not.toContain(words.frame.nav.help);
});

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
