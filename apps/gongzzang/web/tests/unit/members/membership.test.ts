// @vitest-environment node
// Node's Response, like a browser's, gives its body once; happy-dom's gives it again.
import ky from "ky";
import { beforeEach, describe, expect, it, vi } from "vitest";

const signUpPost = vi.fn();
const recordPost = vi.fn();
const consentsPost = vi.fn();
const comeBackPost = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    signUp: { post: (...args: unknown[]) => signUpPost(...args) },
    identityRecord: { post: (...args: unknown[]) => recordPost(...args) },
    comeBack: { post: (...args: unknown[]) => comeBackPost(...args) },
    consentsAnswer: { post: (...args: unknown[]) => consentsPost(...args) },
  },
}));

import {
  answerConsents,
  type ConsentAction,
  type ConsentTerms,
  comeBack,
  firstToAnswer,
  givenKinds,
  recordIdentity,
  requiredAllChosen,
  signUp,
  withConsent,
} from "@/lib/members/membership";

async function refusedWith(
  status: number,
  type: string,
  title: string,
  extra: Record<string, unknown> = {},
): Promise<unknown> {
  const fetch = async () =>
    new Response(
      JSON.stringify({ type: `https://gongzzang.com/errors/${type}`, title, status, ...extra }),
      { status, headers: { "content-type": "application/problem+json" } },
    );
  return ky("https://gongzzang.invalid/me/sign-up", { fetch, retry: 0 }).catch((e) => e);
}

function action(required: ConsentTerms[], offered: ConsentTerms[] = []): ConsentAction {
  return { action: "membership", published: true, required, offered, identity_ready: true };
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

  it("필수 판을 모두 골라야 가입할 수 있고, 선택 판은 고르지 않아도 돼요", () => {
    const terms = action(
      [version("tos", "terms_of_service"), version("privacy", "privacy_policy")],
      [version("mk", "marketing")],
    );
    expect(requiredAllChosen(terms, new Set(["tos"]))).toBe(false);
    expect(requiredAllChosen(terms, new Set(["tos", "privacy"]))).toBe(true);
  });

  it("그사이 필수 판이 바뀌었으면 남은 판을 받아 다시 물어요", async () => {
    const left = action([version("tos-2", "terms_of_service")]);
    signUpPost.mockRejectedValueOnce(
      await refusedWith(403, "consent-required", "동의가 필요한 약관이 있어요", { terms: left }),
    );
    expect(await signUp(["tos"], "fake")).toEqual({ kind: "consentRequired", terms: left });
  });

  it("동의 게이트는 남은 판에 동의하면 같은 요청을 한 번만 다시 보내요", async () => {
    const left = action([version("third", "third_party")]);
    const refusal = await refusedWith(403, "consent-required", "동의가 필요한 약관이 있어요", {
      terms: left,
    });
    const request = vi.fn().mockRejectedValueOnce(refusal).mockResolvedValueOnce("done");
    const ask = vi.fn().mockResolvedValue(true);
    expect(await withConsent(request, ask)).toBe("done");
    expect(ask).toHaveBeenCalledWith(left);
    expect(request).toHaveBeenCalledTimes(2);
  });

  it("동의 게이트에서 닫거나 거부하면 다시 보내지 않고 처음 거절을 그대로 줘요", async () => {
    const refusal = await refusedWith(403, "consent-required", "동의가 필요한 약관이 있어요", {
      terms: action([version("third", "third_party")]),
    });
    const request = vi.fn().mockRejectedValue(refusal);
    await expect(withConsent(request, vi.fn().mockResolvedValue(false))).rejects.toBe(refusal);
    expect(request).toHaveBeenCalledTimes(1);
    // A 403 that names no terms is not the gate's to ask.
    const forbidden = await refusedWith(403, "forbidden", "권한이 없어요");
    const ask = vi.fn();
    await expect(withConsent(vi.fn().mockRejectedValue(forbidden), ask)).rejects.toBe(forbidden);
    expect(ask).not.toHaveBeenCalled();
  });

  it("동의 관리는 종류마다 가장 늦은 답을 봐요", () => {
    const given = givenKinds([
      { terms_id: "mk-1", kind: "marketing", given: true, at: "2026-12-01T00:00:00Z" },
      { terms_id: "mk-2", kind: "marketing", given: false, at: "2026-12-02T00:00:00Z" },
      { terms_id: "third", kind: "third_party", given: true, at: "2026-12-01T00:00:00Z" },
    ]);
    expect([...given]).toEqual(["third_party"]);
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

  it.each([
    ["none", false, 1, "/sign-up"],
    ["left", true, 1, "/come-back"],
    ["member", false, 1, "/identity"],
    ["member", true, 1, "/consents"],
    ["member", true, 0, null],
    ["suspended", false, 1, null],
  ] as const)(
    "%s(본인인증 %s, 남은 필수 판 %i)은 먼저 %s 로 가요",
    (state, verified, left, next) => {
      const required = left ? [version("tos-2", "terms_of_service")] : [];
      expect(
        firstToAnswer({
          state,
          identity_verified: verified,
          suspension: null,
          may_return_until: null,
          terms: action(required),
        }),
      ).toBe(next);
    },
  );

  it("탈퇴한 회원은 본인인증 결과로 돌아오고, 거절은 그대로 던져요", async () => {
    comeBackPost.mockResolvedValueOnce(new Response(null, { status: 204 }));
    expect(await comeBack("fake")).toEqual({ kind: "joined" });
    expect(comeBackPost).toHaveBeenCalledWith({ json: { identity_token: "fake" } });
    const refusal = await refusedWith(409, "erasing", "지우는 중");
    comeBackPost.mockRejectedValueOnce(refusal);
    await expect(comeBack("fake")).rejects.toBe(refusal);
  });

  it("이미 가입된 계정에 연결됐으면 다시 로그인이에요", async () => {
    signUpPost.mockRejectedValueOnce(await refusedWith(409, "member-linked", "연결"));
    expect(await signUp(["tos"], "fake")).toEqual({ kind: "linked" });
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
