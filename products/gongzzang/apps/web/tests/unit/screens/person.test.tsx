/** 사무소의 한 사람: 대표가 정한 직위와 중개사 명부의 구분이 다를 때. */

import type { OrganizationMember } from "@perfectory/platform/member";
import { QueryClient } from "@tanstack/react-query";
import { cleanup, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { colleaguesQuery, peopleChanged } from "@/lib/data/business";
import { PersonPanel } from "@/screens/me/person-panel";
import { answerPlatform, show, words } from "../../show";

vi.mock("next/navigation", () => ({ useRouter: () => ({ push: vi.fn() }) }));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const T = words.business.person;
const NONE = T.roster.none;
const OTHER = "중개사 명부에는 중개보조원으로 나와요";
const MAY_BE: OrganizationMember["may_be"] = [
  { role: "broker", can: ["write_listings", "take_charge", "answer", "offer"] },
  { role: "assistant", can: ["write_listings"] },
];

it.each([
  ["broker", { division: "공인중개사", role: "broker" }, null],
  ["broker", { division: "중개보조원", role: "assistant" }, OTHER],
  ["broker", { division: null, role: "assistant" }, OTHER],
  ["broker", null, NONE],
  ["assistant", null, null],
] as const)("직위 %s, 명부 %j", async (role, roster, said) => {
  const person: OrganizationMember = {
    member_id: "m",
    name: "합성인",
    contact_hint: null,
    joined_at: "2026-12-01T00:00:00Z",
    role,
    may_be: MAY_BE,
    roster,
  };
  answerPlatform(() => Response.json([person]));
  show(<PersonPanel id="o" member="m" />);
  await screen.findByText(T.question);
  for (const each of [NONE, OTHER]) {
    expect(screen.queryByText(each) !== null).toBe(each === said);
  }
  // 직위마다 할 수 있는 일은 서버가 준 대로 말해요.
  expect(screen.getByText("매물을 맡고, 손님에게 답하고, 의뢰에 제안해요")).toBeTruthy();
  expect(screen.getByText("매물을 대신 적어요. 대화는 읽기만 해요")).toBeTruthy();
});

it("직위를 바꾼 뒤에는 들고 있던 그 사무소의 이름과 직위를 다시 읽는다", async () => {
  const client = new QueryClient();
  const [ours, theirs] = [colleaguesQuery("o").queryKey, colleaguesQuery("other").queryKey];
  for (const key of [ours, theirs]) client.setQueryData(key, []);
  await peopleChanged(client, "o");
  expect(client.getQueryState(ours)?.isInvalidated).toBe(true);
  expect(client.getQueryState(theirs)?.isInvalidated).toBe(false);
});
