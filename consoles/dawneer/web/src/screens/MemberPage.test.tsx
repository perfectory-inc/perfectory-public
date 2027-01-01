// @vitest-environment happy-dom
import type { StaffMemberships } from "@perfectory/platform/member";
import { cleanup, screen } from "@testing-library/react";
import { expect, it } from "vitest";

import { id, serves, shows, staffWith } from "../testing/serves";
import { MemberPage } from "./MemberPage";

const ID = id(9);
const found: StaffMemberships = {
  member_name: "서보기",
  suspension: null,
  memberships: [
    {
      organization: { organization_id: ID, kind: "business", name: "가람보기", sigungu_code: null, registration_number: null, corporate_registration_number: null, workplaces: [{ registration_number: "0000000000", trade_name: "가람보기", standing: "open" }], standing: "open" },
      role: "representative",
      active: true,
      verified_through: "staff",
      joined_at: "2026-12-20T04:58:00Z",
      ended_at: null,
      ended_reason: null,
    },
  ],
};

async function shownTo(role: string) {
  serves({ staffMemberships: () => found });
  shows(<MemberPage opened={ID} me={staffWith(role)} />);
  await screen.findByText("가람보기");
  return {
    acts: ["소속에 넣기", "끝내기", "서류 보기", "정지"].filter((name) => screen.queryByRole("button", { name })),
    claims: screen.queryByRole("link", { name: "인증 확인" }) !== null,
  };
}

it("names an office's region, not its code", async () => {
  const [business] = found.memberships;
  if (!business) throw new Error("no place");
  const office = { ...business.organization, kind: "brokerage" as const, name: "솔안사무소", sigungu_code: "99999", registration_number: "99999-1" };
  serves({
    staffMemberships: () => ({ ...found, memberships: [{ ...business, organization: office }] }),
    region_lookup: () => ({ found: [{ asked: "9999900000", region: { full_name: "가람시 새벽구" } }] }),
  });
  shows(<MemberPage opened={ID} me={staffWith("Admin")} />);
  expect(await screen.findByText(/가람시 새벽구/)).toBeTruthy();
  expect(screen.queryByText(/99999 /)).toBeNull();
});

it("offers each person only the acts the API takes from them", async () => {
  expect(await shownTo("BrokerVerifier")).toEqual({ acts: ["소속에 넣기", "끝내기", "서류 보기"], claims: true });
  cleanup();
  for (const role of ["Admin", "Operator"]) {
    expect(await shownTo(role)).toEqual({ acts: ["정지"], claims: false });
    cleanup();
  }
});
