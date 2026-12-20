import ky from "ky";
import { beforeEach, describe, expect, it, vi } from "vitest";

const signUpPost = vi.fn();
const recordPost = vi.fn();
const consentsPost = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    signUp: { post: (...args: unknown[]) => signUpPost(...args) },
    identityRecord: { post: (...args: unknown[]) => recordPost(...args) },
    consentsAnswer: { post: (...args: unknown[]) => consentsPost(...args) },
  },
}));

import {
  answerConsents,
  type ConsentTerms,
  recordIdentity,
  requiredAllChosen,
  signUp,
} from "@/lib/members/membership";

async function refusedWith(status: number, type: string, title: string): Promise<unknown> {
  const fetch = async () =>
    new Response(JSON.stringify({ type: `https://gongzzang.com/errors/${type}`, title, status }), {
      status,
      headers: { "content-type": "application/problem+json" },
    });
  return ky("https://gongzzang.invalid/me/sign-up", { fetch, retry: 0 }).catch((e) => e);
}

function version(terms_id: string, kind: ConsentTerms["kind"]): ConsentTerms {
  return {
    terms_id,
    kind,
    title: terms_id,
    effective_from: "2026-12-20",
    major: true,
    body: "본문",
    recipients: [],
    refusal_right: "",
    refusal_consequence: "",
  };
}

describe("가입과 약관 동의", () => {
  beforeEach(() => {
    signUpPost.mockReset();
    recordPost.mockReset();
    consentsPost.mockReset();
  });

  it("필수 판을 모두 골라야 가입할 수 있어요", () => {
    const terms = [
      version("tos", "terms_of_service"),
      version("privacy", "privacy_policy"),
      version("mk", "marketing"),
    ];
    expect(requiredAllChosen(terms, new Set(["tos"]))).toBe(false);
    expect(requiredAllChosen(terms, new Set(["tos", "privacy"]))).toBe(true);
  });

  it("고른 판과 본인인증 결과 토큰을 보내요", async () => {
    signUpPost.mockResolvedValue(new Response(null, { status: 201 }));
    expect(await signUp(["tos", "privacy"], "fake-identity-token")).toEqual({ kind: "joined" });
    expect(signUpPost).toHaveBeenCalledWith({
      json: { consents: ["tos", "privacy"], identity_token: "fake-identity-token" },
    });
  });

  it("본인인증이 없는 회원은 한 번 본인인증하고, 같은 분의 계정이 있으면 다시 로그인이에요", async () => {
    recordPost.mockResolvedValueOnce(new Response(null, { status: 204 }));
    expect(await recordIdentity("fake")).toEqual({ kind: "joined" });
    expect(recordPost).toHaveBeenCalledWith({ json: { identity_token: "fake" } });
    recordPost.mockRejectedValueOnce(await refusedWith(409, "member-linked", "연결"));
    expect(await recordIdentity("fake")).toEqual({ kind: "linked" });
    recordPost.mockRejectedValueOnce(
      await refusedWith(503, "identity-unavailable", "본인인증 준비 중이에요"),
    );
    expect(await recordIdentity("fake")).toEqual({
      kind: "refused",
      message: "본인인증 준비 중이에요",
    });
  });

  it("이미 가입된 계정에 연결됐으면 다시 로그인, 탈퇴 처리 중이면 그 안내예요", async () => {
    signUpPost.mockRejectedValueOnce(await refusedWith(409, "member-linked", "연결"));
    expect(await signUp(["tos"], "fake")).toEqual({ kind: "linked" });
    signUpPost.mockRejectedValueOnce(await refusedWith(409, "member-leaving", "탈퇴"));
    expect(await signUp(["tos"], "fake")).toEqual({ kind: "leaving" });
  });

  it("그 밖의 거절은 공짱 API 의 사유를 보여요", async () => {
    signUpPost.mockRejectedValue(
      await refusedWith(422, "terms-required", "필수 약관에 동의해야 해요"),
    );
    expect(await signUp([], "fake")).toEqual({
      kind: "refused",
      message: "필수 약관에 동의해야 해요",
    });
  });

  it("다시 묻는 판에 판마다 답해요", async () => {
    consentsPost.mockResolvedValue(new Response(null, { status: 204 }));
    await answerConsents([{ terms_id: "tos", given: true }]);
    expect(consentsPost).toHaveBeenCalledWith({
      json: { answers: [{ terms_id: "tos", given: true }] },
    });
  });
});
