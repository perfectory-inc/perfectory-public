import { beforeEach, describe, expect, it, vi } from "vitest";

const post = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    businessClaim: { postJson: (...args: unknown[]) => post(...args) },
  },
}));

import { claimBusiness, formatBusinessNo } from "@/lib/members/businesses";

describe("사업자 인증", () => {
  beforeEach(() => post.mockReset());

  it("사업자번호는 숫자만 보내고 인증된 사업자를 읽어요", async () => {
    const membership = {
      business_id: "b",
      business_no: "9999900001",
      verified_by: "nts",
      since: "2026-12-20T00:00:00Z",
    };
    post.mockResolvedValue(membership);
    expect(await claimBusiness(" 999-99-00001 ", "2020-01-01", "token")).toEqual(membership);
    expect(post).toHaveBeenCalledWith({
      json: { business_no: "9999900001", start_date: "2020-01-01", identity_token: "token" },
    });
  });

  it("사업자번호를 000-00-00000 으로 보여 줘요", () => {
    expect(formatBusinessNo("9999900001")).toBe("999-99-00001");
    expect(formatBusinessNo("123")).toBe("123");
  });
});
