/** 회원 서비스가 잠깐 답하지 않아 틀이 그냥 연 화면에서, 가입 전인 사람이 회원의 일을 할 때. */

import { takeInterest } from "@perfectory/platform/member";
import { unreadNotificationsOptions } from "@perfectory/platform/member/query";
import { Panel } from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { useMutation, useQuery } from "@tanstack/react-query";
import { screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { useAside } from "@/lib/aside";
import { SignedInProvider } from "@/lib/session/signed-in";
import { useContacting } from "@/screens/deals/contacting";
import { Heart } from "@/screens/find/heart";
import { JoinFirst } from "@/screens/frame/join-first";
import { Contact as Talks } from "@/screens/talks/contact";
import { NewTalk } from "@/screens/talks/new-talk";
import { answerPlatform, press, refusal, said, show, words } from "@/tests/show";

vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
}));
const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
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

it.each([
  ["가입 전이라 거절된 것은 못 불러온 것이 아니에요", 404, "not_a_member", 0],
  ["서비스가 답하지 않은 것은 못 불러왔다고 말해요", 503, "unavailable", 1],
])("%s", async (_what, status, code, times) => {
  function Beside() {
    const read = useRead(unreadNotificationsOptions());
    useAside(read, "unread");
    return <p>{`읽기 ${said(read)}`}</p>;
  }
  answerPlatform(() => refusal(status, code));
  open(
    <Panel title="판">
      <Beside />
    </Panel>,
  );
  await screen.findByText("읽기 lost");
  expect(screen.queryAllByText(new RegExp(words.frame.lost.unread))).toHaveLength(times);
});

it("다른 창에서 로그아웃한 뒤 누르면 다시 로그인할지 묻고, 로그인하면 보던 매물로 돌아올 주소를 보내요", async () => {
  const submit = vi.spyOn(HTMLFormElement.prototype, "submit").mockReturnValue();
  answerPlatform(() => refusal(401, "session-required"));
  open(<Write />);
  press("쓰기");
  await screen.findByText(words.frame.signedOut.title);
  press(words.frame.signedOut.go);
  const form = submit.mock.contexts[0] as HTMLFormElement;
  expect(new FormData(form).get("returnTo")).toBe(HERE);
  expect(form.action).toContain("/api/auth/login");
});

it("읽는 일이 로그인이 끝나 거절되면 틀을 한 번만 다시 읽어요", async () => {
  function Read() {
    const read = useQuery({ ...unreadNotificationsOptions(), refetchInterval: 5 });
    return <p>{`읽음 ${Math.min(read.errorUpdateCount, 3)}`}</p>;
  }
  router.refresh.mockReset();
  answerPlatform(() => refusal(401, "session-required"));
  open(<Read />);
  await screen.findByText("읽음 3");
  expect(router.refresh).toHaveBeenCalledTimes(1);
  expect(screen.queryByText(words.frame.signedOut.title)).toBeNull();
});
