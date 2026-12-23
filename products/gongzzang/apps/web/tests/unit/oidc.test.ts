// @vitest-environment node

import { createLocalJWKSet, exportJWK, generateKeyPair, SignJWT } from "jose";
import { type AuthorizationServer, ResponseBodyError } from "oauth4webapi";
import { describe, expect, it } from "vitest";
import {
  accessTokenJti,
  buildAuthorizationUrl,
  buildEndSessionUrl,
  generatePkceParams,
  refreshRefused,
} from "@/lib/oidc";

const ISSUER = "https://auth.example.test";

/** The two endpoints sit at paths no code spells, so a hand-written path cannot pass. */
const discovered: AuthorizationServer = {
  issuer: ISSUER,
  authorization_endpoint: `${ISSUER}/discovered/authorize`,
  end_session_endpoint: `${ISSUER}/discovered/end-session`,
};

async function signingKey(kid: string) {
  const { privateKey, publicKey } = await generateKeyPair("RS256");
  const jwk = { ...(await exportJWK(publicKey)), kid, alg: "RS256", use: "sig" };
  return { privateKey, jwk };
}

function accessToken(privateKey: CryptoKey, kid: string, claims: Record<string, unknown>) {
  return new SignJWT(claims)
    .setProtectedHeader({ alg: "RS256", kid })
    .setIssuer(ISSUER)
    .setIssuedAt()
    .setExpirationTime("5m")
    .sign(privateKey);
}

describe("oidc helpers", () => {
  it("generatePkceParams returns code_verifier (43+ chars), code_challenge, state, nonce", async () => {
    const p = await generatePkceParams();
    expect(p.code_verifier.length).toBeGreaterThanOrEqual(43);
    expect(p.code_challenge.length).toBeGreaterThanOrEqual(43);
    expect(p.state.length).toBeGreaterThanOrEqual(32);
    expect(p.nonce.length).toBeGreaterThanOrEqual(32);
  });

  it("buildAuthorizationUrl starts from the discovered authorization_endpoint", () => {
    const url = buildAuthorizationUrl(discovered, {
      clientId: "demo",
      redirectUri: "http://localhost:3000/cb",
      scope: "openid profile email offline_access",
      code_challenge: "abc",
      state: "s",
      nonce: "n",
    });
    const u = new URL(url);
    expect(u.origin + u.pathname).toBe(`${ISSUER}/discovered/authorize`);
    expect(u.searchParams.get("response_type")).toBe("code");
    expect(u.searchParams.get("client_id")).toBe("demo");
    expect(u.searchParams.get("redirect_uri")).toBe("http://localhost:3000/cb");
    expect(u.searchParams.get("scope")).toBe("openid profile email offline_access");
    expect(u.searchParams.get("code_challenge")).toBe("abc");
    expect(u.searchParams.get("code_challenge_method")).toBe("S256");
    expect(u.searchParams.get("state")).toBe("s");
    expect(u.searchParams.get("nonce")).toBe("n");
  });

  it("buildEndSessionUrl starts from the discovered end_session_endpoint", () => {
    const url = buildEndSessionUrl(discovered, {
      clientId: "demo",
      idTokenHint: "abc.def.ghi",
      postLogoutRedirectUri: "http://localhost:3000/",
    });
    const u = new URL(String(url));
    expect(u.origin + u.pathname).toBe(`${ISSUER}/discovered/end-session`);
    expect(u.searchParams.get("client_id")).toBe("demo");
    expect(u.searchParams.get("id_token_hint")).toBe("abc.def.ghi");
    expect(u.searchParams.get("post_logout_redirect_uri")).toBe("http://localhost:3000/");
  });

  it("buildEndSessionUrl is null when the issuer offers no end_session_endpoint", () => {
    const url = buildEndSessionUrl(
      { issuer: ISSUER },
      { clientId: "demo", idTokenHint: "", postLogoutRedirectUri: "http://localhost:3000/" },
    );
    expect(url).toBeNull();
  });

  it("accessTokenJti reads jti only from a token the issuer's key signed", async () => {
    const { privateKey, jwk } = await signingKey("k1");
    const keys = createLocalJWKSet({ keys: [jwk] });
    const token = await accessToken(privateKey, "k1", { jti: "jti-1" });

    await expect(accessTokenJti(token, keys, ISSUER)).resolves.toBe("jti-1");
  });

  it("accessTokenJti rejects a token signed by another key, whatever its payload says", async () => {
    const { jwk } = await signingKey("k1");
    const forger = await signingKey("k1");
    const keys = createLocalJWKSet({ keys: [jwk] });
    const forged = await accessToken(forger.privateKey, "k1", { jti: "jti-chosen-by-caller" });

    await expect(accessTokenJti(forged, keys, ISSUER)).rejects.toThrow();
  });

  it("accessTokenJti rejects a verified token without jti", async () => {
    const { privateKey, jwk } = await signingKey("k1");
    const keys = createLocalJWKSet({ keys: [jwk] });
    const token = await accessToken(privateKey, "k1", {});

    await expect(accessTokenJti(token, keys, ISSUER)).rejects.toThrow(/jti/);
  });
});

describe("a failed refresh", () => {
  const answered = (status: number, error: string) =>
    new ResponseBodyError("refused", {
      cause: { error },
      response: new Response(null, { status }),
    });

  it("is a refusal only when the issuer turned the token down", () => {
    // Zitadel 이 잠긴 계정에 주는 답.
    expect(refreshRefused(answered(400, "invalid_request"))).toBe(true);
    expect(refreshRefused(answered(400, "invalid_grant"))).toBe(true);
    expect(refreshRefused(answered(500, "server_error"))).toBe(false);
    expect(refreshRefused(answered(429, "slow_down"))).toBe(false);
    expect(refreshRefused(new TypeError("fetch failed"))).toBe(false);
  });
});
