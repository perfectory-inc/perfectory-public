import ky from "ky";
import { beforeEach, describe, expect, it, vi } from "vitest";

const postJson = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: { brokerageClaim: { postJson: (...args: unknown[]) => postJson(...args) } },
}));

import { claimBrokerage, claimRefusal } from "@/lib/members/brokerages";

async function refusedWith(status: number, body: string): Promise<unknown> {
  const fetch = async () =>
    new Response(body, { status, headers: { "content-type": "application/problem+json" } });
  return ky("https://gongzzang.invalid/me/brokerages", { fetch, retry: 0 }).catch((e) => e);
}

describe("중개사 인증", () => {
  beforeEach(() => postJson.mockReset());

  it("고른 번호 하나만 보내요", async () => {
    postJson.mockResolvedValue({
      brokerage_id: "b",
      member_id: "m",
      role: "broker",
      since: "2026-12-20T00:00:00Z",
    });
    const membership = await claimBrokerage(" 홍길동 ", "registration", " 11-2026-0001 ");
    expect(postJson).toHaveBeenCalledWith({
      json: { name: "홍길동", license_no: null, registration_no: "11-2026-0001" },
    });
    expect(membership.role).toBe("broker");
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
