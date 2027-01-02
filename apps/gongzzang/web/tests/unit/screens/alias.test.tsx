/** 별명: 내 정보에는 내 것, 사업자의 판에는 회사 것. */

import type { Alias } from "@perfectory/platform/member";
import { Toasts } from "@perfectory/ui";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { MePanel } from "@/screens/me/me-panel";
import { OrganizationPanel } from "@/screens/me/organization-panel";
import { membership } from "../../selling";
import { answerPlatform, press, show, words } from "../../show";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), refresh: vi.fn() }),
  usePathname: () => "/me",
}));

const T = words.me.alias;
let alias: Alias;
let memberships: unknown[];
let sent: ReturnType<typeof answerPlatform>;

beforeEach(() => {
  alias = { name: "조용한 공장", of_business: false };
  memberships = [];
  sent = answerPlatform((call, body) => {
    const said = {
      "GET /me": { contact: { name: "합성인", email: null, phone: null } },
      "GET /me/alias": alias,
      "GET /me/claims": [],
      "GET /me/memberships": memberships,
    }[call];
    if (said) return Response.json(said);
    if (call === "PUT /me/alias") return Response.json({ ...alias, ...(body as object) });
    return undefined;
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const change = async (to: string) => {
  const box = await screen.findByRole("textbox", { name: T.label });
  fireEvent.change(box, { target: { value: to } });
  press(T.save);
};

it("내 별명을 보고 바꿔요", async () => {
  show(
    <>
      <MePanel />
      <Toasts />
    </>,
  );
  fireEvent.click(await screen.findByRole("button", { name: /조용한 공장/ }));
  await change(" 새벽 창고 ");
  await waitFor(() => expect(sent("PUT /me/alias")).toEqual([{ name: "새벽 창고" }]));
  expect(await screen.findByRole("button", { name: /새벽 창고/ })).toBeTruthy();
  expect(await screen.findByText(T.done)).toBeTruthy();
});

it("아직 없으면 저절로 지어진다고 말해요", async () => {
  alias = { name: null, of_business: false };
  show(<MePanel />);
  expect(await screen.findByText(T.none)).toBeTruthy();
});

it("사업자의 별명은 내 정보가 아니라 그 사업자의 판에 있고, 먼저 들어간 한 곳에만 있어요", async () => {
  alias = { name: "조용한 공장", of_business: true };
  const { organization, ...rest } = membership("business");
  const later = {
    ...rest,
    organization: { ...organization, organization_id: "later" },
    joined_at: "2026-12-09T00:00:00Z",
  };
  memberships = [later, membership("business")];
  show(<OrganizationPanel id="business" />);
  fireEvent.click(await screen.findByRole("button", { name: /조용한 공장/ }));
  expect(await screen.findByRole("heading", { name: T.ask.business })).toBeTruthy();
  cleanup();
  for (const panel of [<MePanel key="me" />, <OrganizationPanel key="later" id="later" />]) {
    const { container } = show(panel);
    await waitFor(() =>
      expect(within(container).queryAllByRole("button").length).toBeGreaterThan(2),
    );
    expect(screen.queryByText(/조용한 공장/)).toBeNull();
    cleanup();
  }
});
