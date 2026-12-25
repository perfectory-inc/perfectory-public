/** 사무소의 한 사람: 대표가 정한 직위와 중개사 명부의 구분이 다를 때. */

import type { OrganizationMember } from "@perfectory/platform/member";
import { cleanup, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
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
    roster,
  };
  answerPlatform(() => Response.json([person]));
  show(<PersonPanel id="o" member="m" />);
  await screen.findByText(T.question);
  for (const each of [NONE, OTHER]) {
    expect(screen.queryByText(each) !== null).toBe(each === said);
  }
});
