/** 회원 서비스가 잠깐 답하지 않아 틀이 그냥 연 화면에서, 가입 전인 사람이 회원의 일을 할 때. */

import { takeInterest } from "@perfectory/platform/member";
import { useMutation } from "@tanstack/react-query";
import { screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { SignedInProvider } from "@/lib/session/signed-in";
import { useContacting } from "@/screens/deals/contacting";
import { Heart } from "@/screens/find/heart";
import { JoinFirst } from "@/screens/frame/join-first";
import { Contact as Talks } from "@/screens/talks/contact";
import { NewTalk } from "@/screens/talks/new-talk";
import { answerPlatform, press, refusal, show, words } from "@/tests/show";

vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
}));
const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  usePathname: () => "/listings",
  useParams: () => ({}),
  useSelectedLayoutSegments: () => [],
  useSearchParams: () => new URLSearchParams("listing=one"),
}));

const T = words.frame.join;
const HERE = "/listings?p=listing.one";
const TO_JOIN = `/sign-up?${new URLSearchParams({ returnTo: HERE })}`;
const VIEW = {
  listing: { listing_id: "one", transaction_method: "direct", deal_type: "lease" },
  organization_id: null,
} as never;

function Contact() {
  return useContacting(VIEW, undefined).button;
}
function Write() {
  const { mutate } = useMutation({
    mutationFn: async () => {
      await takeInterest({ path: { target_kind: "listing", target_id: "one" } });
    },
  });
  return (
    <button type="button" onClick={() => mutate()}>
      쓰기
    </button>
  );
}

const open = (ui: React.ReactNode) =>
  show(
    <SignedInProvider signedIn>
      <JoinFirst>{ui}</JoinFirst>
    </SignedInProvider>,
  );

beforeEach(() => {
  router.push.mockReset();
  window.history.replaceState(null, "", HERE);
  // 매물은 누구나 봐요.
  answerPlatform((call) =>
    call === "GET /listings/one" ? Response.json(VIEW) : refusal(404, "not_a_member"),
  );
});

it.each([
  ["관심", <Heart key="heart" of="listing" id="one" />, words.find.heart.listing.keep],
  ["연락하기", <Contact key="contact" />, words.deals.contact.contact],
  ["그 밖의 쓰기", <Write key="write" />, "쓰기"],
])(
  "%s: 가입을 마치면 쓸 수 있다고 하고, 가입하면 보던 매물로 돌아올 주소로 가요",
  async (_what, ui, name) => {
    open(ui);
    await screen.findByRole("button", { name });
    expect(screen.queryByText(T.title)).toBeNull();
    await waitFor(() => {
      press(name);
      expect(screen.getByText(T.title)).toBeTruthy();
    });
    press(T.go);
    expect(router.push).toHaveBeenLastCalledWith(TO_JOIN);
  },
);

it.each([
  ["판", <NewTalk key="new" />],
  ["목록", <Talks key="talks">{null}</Talks>],
])(
  "주소로 바로 연 %s은 불러오지 못했다는 말 대신 가입으로 가는 단추를 보여요",
  async (_what, ui) => {
    open(ui);
    await screen.findByText(T.title);
    press(T.go);
    expect(router.push).toHaveBeenLastCalledWith(TO_JOIN);
  },
);
