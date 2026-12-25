import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const post = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    identityVerification: { postJson: (...args: unknown[]) => post(...args) },
  },
}));

import {
  IDENTITY_RETURN_CHANNEL,
  IdentityNotFinished,
  IdentityWindowBlocked,
  identityRefusal,
  identityToken,
  verifyIdentity,
} from "@/lib/members/identity";

describe("본인인증", () => {
  const popup = { location: { href: "about:blank" }, close: vi.fn(), closed: false };

  beforeEach(() => {
    post.mockReset();
    popup.close.mockReset();
    popup.closed = false;
    vi.spyOn(window, "open").mockReturnValue(popup as unknown as Window);
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("창을 기관 주소로 보내고, 돌아온 거래 번호를 handle 에 이어 줘요", async () => {
    post.mockResolvedValue({ auth_url: "https://window.test/S1", handle: "sealed" });
    const pending = verifyIdentity();
    await vi.waitFor(() => expect(popup.location.href).toBe("https://window.test/S1"));
    expect(post).toHaveBeenCalledWith({
      json: { return_url: `${window.location.origin}/identity-return` },
    });
    const returned = new BroadcastChannel(IDENTITY_RETURN_CHANNEL);
    returned.postMessage("w-1");
    returned.close();
    expect(await pending).toBe("sealed.w-1");
  });

  it("돌아온 화면에 거래 번호가 없으면 끝나지 않은 거예요", async () => {
    post.mockResolvedValue({ auth_url: "https://window.test/S1", handle: "sealed" });
    const pending = verifyIdentity();
    await vi.waitFor(() => expect(popup.location.href).toBe("https://window.test/S1"));
    const returned = new BroadcastChannel(IDENTITY_RETURN_CHANNEL);
    returned.postMessage(null);
    returned.close();
    await expect(identityToken(pending)).rejects.toBeInstanceOf(IdentityNotFinished);
  });

  it("손으로 닫은 창은 바로 끝나지 않은 인증이에요", async () => {
    vi.useFakeTimers();
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    post.mockResolvedValue({ auth_url: "https://window.test/S1", handle: "sealed" });
    const pending = verifyIdentity();
    await vi.advanceTimersByTimeAsync(5_000);
    popup.closed = true;
    await vi.advanceTimersByTimeAsync(1_000);
    expect(await pending).toBeNull();
  });

  it("기관 화면이 opener 를 끊어 닫힌 것처럼 보이는 창은 끝까지 기다려요", async () => {
    vi.useFakeTimers();
    const focus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
    post.mockResolvedValue({ auth_url: "https://window.test/S1", handle: "sealed" });
    const pending = verifyIdentity();
    popup.closed = true;
    await vi.advanceTimersByTimeAsync(1_000);
    focus.mockReturnValue(true);
    await vi.advanceTimersByTimeAsync(5_000);
    vi.useRealTimers();
    const returned = new BroadcastChannel(IDENTITY_RETURN_CHANNEL);
    returned.postMessage("w-1");
    returned.close();
    expect(await pending).toBe("sealed.w-1");
  });

  it("회원 서비스가 시작하지 못하면 창을 닫아요", async () => {
    post.mockRejectedValue(new Error("503"));
    await expect(verifyIdentity()).rejects.toThrow("503");
    expect(popup.close).toHaveBeenCalled();
  });

  it("막힌 창과 끝나지 않은 인증을 문구 열쇠로 나눠요", async () => {
    vi.spyOn(window, "open").mockReturnValue(null);
    const blocked = await verifyIdentity().catch((error: unknown) => error);
    expect(blocked).toBeInstanceOf(IdentityWindowBlocked);
    expect(identityRefusal(blocked)).toBe("blocked");
    expect(identityRefusal(new IdentityNotFinished())).toBe("unfinished");
    expect(identityRefusal(new Error("other"))).toBeNull();
  });
});
