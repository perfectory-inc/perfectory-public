/** 매물에 연락하는 단추: 누르면 어디로 가는지 알게 된 뒤에만 보여요. */

import { act, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { SignedInProvider } from "@/lib/session/signed-in";
import { useContacting } from "@/screens/deals/contacting";
import { answerPlatform, press, show, words } from "@/tests/show";

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  usePathname: () => "/listings",
  useParams: () => ({}),
  useSelectedLayoutSegments: () => [],
  useSearchParams: () => new URLSearchParams(),
}));

const VIEW = {
  listing: { listing_id: "one", transaction_method: "direct", deal_type: "sale" },
  organization_id: null,
} as never;
const NOTICE = {
  notice: { version: 7, direct_only: false, words: { direct_fee: "없음", entrust_fee: "0.9%" } },
};
const CONTACT = words.deals.contact.contact;

function Contact() {
  const { button, ask } = useContacting(VIEW, undefined);
  return (
    <>
      {button}
      {ask && <h2>{ask.title}</h2>}
    </>
  );
}

beforeEach(() => router.push.mockReset());

it.each([
  ["중개법인의 글", "notice"],
  ["이미 하는 이야기", "conversations"],
])("기다리는 동안에는(%s) 단추가 없고, 오면 두 길을 물어요", async (_, late) => {
  let come = () => {};
  const waited = new Promise<void>((go) => {
    come = go;
  });
  answerPlatform((call) => {
    const said = Response.json(
      call.includes("notice") ? NOTICE : call.includes("conversations") ? { items: [] } : [],
    );
    return call.includes(late) ? waited.then(() => said) : said;
  });
  show(
    <SignedInProvider signedIn>
      <Contact />
    </SignedInProvider>,
  );
  await act(() => new Promise((then) => setTimeout(then, 50)));
  expect(screen.queryByRole("button", { name: CONTACT })).toBeNull();
  come();
  await screen.findByRole("button", { name: CONTACT });
  press(CONTACT);
  expect(screen.getByRole("heading", { name: words.deals.how.title })).toBeVisible();
  expect(router.push).not.toHaveBeenCalled();
});
