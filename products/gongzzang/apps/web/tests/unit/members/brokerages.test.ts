import ky from "ky";
import { beforeEach, describe, expect, it, vi } from "vitest";

const post = vi.fn();
const decide = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    brokerageClaim: { post: (...args: unknown[]) => post(...args) },
    brokerageRequestDecision: { post: (...args: unknown[]) => decide(...args) },
  },
}));

import { claimBrokerage, claimRefusal, decideBrokerageRequest } from "@/lib/members/brokerages";

async function refusedWith(status: number, body: string): Promise<unknown> {
  const fetch = async () =>
    new Response(body, { status, headers: { "content-type": "application/problem+json" } });
  return ky("https://gongzzang.invalid/me/brokerages", { fetch, retry: 0 }).catch((e) => e);
}

describe("중개사 인증", () => {
  beforeEach(() => {
    post.mockReset();
    decide.mockReset();
  });

  it("대표는 바로 소속이 돼요", async () => {
    post.mockResolvedValue(
      Response.json({ brokerage_id: "b", role: "representative", since: "2026-12-20T00:00:00Z" }),
    );
    const result = await claimBrokerage(" 11-2026-0001 ", "token");
    expect(post).toHaveBeenCalledWith({
      json: { registration_no: "11-2026-0001", identity_token: "token" },
    });
    expect(result).toEqual({
      kind: "joined",
      membership: { brokerage_id: "b", role: "representative", since: "2026-12-20T00:00:00Z" },
    });
  });

  it("대표가 아니면 대표 승인 대기예요(202)", async () => {
    const request = {
      brokerage_id: "b",
      member_id: "m",
      role: "broker",
      requested_at: "2026-12-20T00:00:00Z",
    };
    post.mockResolvedValue(Response.json(request, { status: 202 }));
    expect(await claimBrokerage("11-2026-0001", "token")).toEqual({ kind: "requested", request });
  });

  it("대표의 승인·거절은 사무소와 회원을 경로로 보내요", async () => {
    decide.mockResolvedValue(new Response(null, { status: 204 }));
    await decideBrokerageRequest("b", "m", false);
    expect(decide).toHaveBeenCalledWith(
      { brokerage_id: "b", member_id: "m" },
      { json: { approve: false } },
    );
  });

  it("거절 사유는 공짱 API 문제 응답의 제목이에요", async () => {
    const error = await refusedWith(
      422,
      JSON.stringify({ title: "중개사 명부에서 찾지 못했어요" }),
    );
    expect(await claimRefusal(error)).toBe("중개사 명부에서 찾지 못했어요");
  });

  it("제목이 없거나 HTTP 거절이 아니면 사유가 없어요", async () => {
    expect(await claimRefusal(await refusedWith(502, "not json"))).toBeNull();
    expect(await claimRefusal(new Error("network"))).toBeNull();
  });
});
