// @vitest-environment node
// Node's Response, like a browser's, gives its body once; happy-dom's gives it again.
import ky from "ky";
import { beforeEach, describe, expect, it, vi } from "vitest";

const claim = vi.fn();
const join = vi.fn();
const invite = vi.fn();
const remake = vi.fn();
const role = vi.fn();
const remove = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    brokerageClaim: { postJson: (...args: unknown[]) => claim(...args) },
    brokerageJoin: { postJson: (...args: unknown[]) => join(...args) },
    brokerageInvite: { getJson: (...args: unknown[]) => invite(...args) },
    brokerageInviteRemake: { postJson: (...args: unknown[]) => remake(...args) },
    officeMemberRole: { post: (...args: unknown[]) => role(...args) },
    officeMemberRemove: { post: (...args: unknown[]) => remove(...args) },
  },
}));

import {
  claimBrokerage,
  claimRefusal,
  fetchBrokerageInvite,
  inviteLink,
  joinBrokerage,
  removeOfficeMember,
  setOfficeMemberRole,
} from "@/lib/members/brokerages";

async function refusedWith(status: number, body: string): Promise<unknown> {
  const fetch = async () =>
    new Response(body, { status, headers: { "content-type": "application/problem+json" } });
  return ky("https://gongzzang.invalid/me/brokerages", { fetch, retry: 0 }).catch((e) => e);
}

const membership = { brokerage_id: "b", role: "assistant", since: "2026-12-20T00:00:00Z" };
const code = {
  brokerage_id: "b",
  code: "K7QM2XRD",
  made_at: "2026-12-20T00:00:00Z",
  expires_at: "2027-01-19T00:00:00Z",
};

describe("중개사 인증", () => {
  beforeEach(() => {
    for (const call of [claim, join, invite, remake, role, remove]) call.mockReset();
  });

  it("대표는 등록번호로 바로 소속이 돼요", async () => {
    claim.mockResolvedValue({ ...membership, role: "representative" });
    const result = await claimBrokerage(" 11-2026-0001 ", "token");
    expect(claim).toHaveBeenCalledWith({
      json: { registration_no: "11-2026-0001", identity_token: "token" },
    });
    expect(result.role).toBe("representative");
  });

  it("초대 코드로 합류하면 대표가 받는 단계 없이 소속이에요", async () => {
    join.mockResolvedValue(membership);
    expect(await joinBrokerage("K7QM2XRD", "token")).toEqual(membership);
    expect(join).toHaveBeenCalledWith({ code: "K7QM2XRD" }, { json: { identity_token: "token" } });
  });

  it("대표는 초대 코드를 보거나 다시 만들어요", async () => {
    invite.mockResolvedValue(code);
    remake.mockResolvedValue({ ...code, code: "ZZZZ0000" });
    expect(await fetchBrokerageInvite("b")).toEqual(code);
    expect((await fetchBrokerageInvite("b", true)).code).toBe("ZZZZ0000");
    expect(invite).toHaveBeenCalledWith({ brokerage_id: "b" });
    expect(remake).toHaveBeenCalledWith({ brokerage_id: "b" });
    expect(inviteLink("https://gongzzang.invalid", "K7QM2XRD")).toBe(
      "https://gongzzang.invalid/invite/K7QM2XRD",
    );
  });

  it("대표는 직위를 정하고 내보내요: 사무소와 회원을 경로로 보내요", async () => {
    role.mockResolvedValue(Response.json(membership));
    remove.mockResolvedValue(new Response(null, { status: 204 }));
    await setOfficeMemberRole("b", "m", "broker");
    await removeOfficeMember("b", "m");
    expect(role).toHaveBeenCalledWith(
      { brokerage_id: "b", member_id: "m" },
      { json: { role: "broker" } },
    );
    expect(remove).toHaveBeenCalledWith({ brokerage_id: "b", member_id: "m" });
  });

  it("거절 사유는 공짱 API 문제 응답의 제목이에요", async () => {
    const error = await refusedWith(
      422,
      JSON.stringify({ title: "중개사 명부에서 찾지 못했어요" }),
    );
    expect(claimRefusal(error)).toBe("중개사 명부에서 찾지 못했어요");
  });

  it("제목이 없거나 HTTP 거절이 아니면 사유가 없어요", async () => {
    expect(claimRefusal(await refusedWith(502, "not json"))).toBeNull();
    expect(claimRefusal(new Error("network"))).toBeNull();
  });
});
