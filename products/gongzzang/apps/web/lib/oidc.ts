import { createRemoteJWKSet, type JWTVerifyGetKey, jwtVerify } from "jose";
import * as oauth from "oauth4webapi";

export interface PkceParams {
  code_verifier: string;
  code_challenge: string;
  state: string;
  nonce: string;
}

export async function generatePkceParams(): Promise<PkceParams> {
  const code_verifier = oauth.generateRandomCodeVerifier();
  const code_challenge = await oauth.calculatePKCECodeChallenge(code_verifier);
  return {
    code_verifier,
    code_challenge,
    state: oauth.generateRandomState(),
    nonce: oauth.generateRandomNonce(),
  };
}

export interface AuthUrlInput {
  clientId: string;
  redirectUri: string;
  scope: string;
  code_challenge: string;
  state: string;
  nonce: string;
}

/** 로그인 주소 — 발견 문서(discovery)의 `authorization_endpoint` 에서 만든다(경로를 손으로 쓰지 않는다). */
export function buildAuthorizationUrl(as: oauth.AuthorizationServer, i: AuthUrlInput): string {
  if (!as.authorization_endpoint) {
    throw new Error("oidc: discovery document has no authorization_endpoint");
  }
  const u = new URL(as.authorization_endpoint);
  u.searchParams.set("response_type", "code");
  u.searchParams.set("client_id", i.clientId);
  u.searchParams.set("redirect_uri", i.redirectUri);
  u.searchParams.set("scope", i.scope);
  u.searchParams.set("code_challenge", i.code_challenge);
  u.searchParams.set("code_challenge_method", "S256");
  u.searchParams.set("state", i.state);
  u.searchParams.set("nonce", i.nonce);
  return u.toString();
}

export interface EndSessionInput {
  clientId: string;
  idTokenHint: string;
  postLogoutRedirectUri: string;
}

/**
 * IdP 로그아웃 주소 — 발견 문서의 `end_session_endpoint`(OpenID RP-Initiated Logout 1.0). 문서에 없으면
 * `null`: 로컬 세션만 끝낸다. 더니어(consoles/dawneer/server/src/app.rs `logout`)와 같은 모양이다.
 */
export function buildEndSessionUrl(
  as: oauth.AuthorizationServer,
  i: EndSessionInput,
): string | null {
  if (!as.end_session_endpoint) return null;
  const u = new URL(as.end_session_endpoint);
  u.searchParams.set("client_id", i.clientId);
  if (i.idTokenHint) u.searchParams.set("id_token_hint", i.idTokenHint);
  u.searchParams.set("post_logout_redirect_uri", i.postLogoutRedirectUri);
  return u.toString();
}

let _as: oauth.AuthorizationServer | null = null;

export async function discoverAs(issuer: string): Promise<oauth.AuthorizationServer> {
  if (_as && _as.issuer === issuer) return _as;
  // Dev (localhost HTTP): oauth4webapi 의 HTTPS 강제 우회.
  // Production (HTTPS) 에서는 default 동작 (HTTPS only).
  const isDev = process.env.NODE_ENV !== "production";
  const discoveryOpts: oauth.DiscoveryRequestOptions = { algorithm: "oidc" };
  if (isDev) {
    discoveryOpts[oauth.allowInsecureRequests] = true;
  }
  const resp = await oauth.discoveryRequest(new URL(issuer), discoveryOpts);
  _as = await oauth.processDiscoveryResponse(new URL(issuer), resp);
  return _as;
}

// Dev 에서 oauth4webapi 의 token endpoint HTTPS 강제 우회용.
const insecureOpts: Record<symbol, true> =
  process.env.NODE_ENV !== "production" ? { [oauth.allowInsecureRequests]: true } : {};

export interface TokenResult {
  access_token: string;
  refresh_token: string;
  id_token: string;
  expires_in: number;
  jti: string;
  sub: string;
  /** Zitadel 이 준 프로젝트 역할 전부(정렬). 없으면 빈 목록 — 기본 역할을 만들지 않는다. */
  roles: string[];
}

export async function exchangeCode(input: {
  issuer: string;
  clientId: string;
  redirectUri: string;
  callbackUrl: URL; // /api/auth/callback?code=&state=
  expectedState: string;
  code_verifier: string;
  expectedNonce: string;
}): Promise<TokenResult> {
  const as = await discoverAs(input.issuer);
  // Public client (PKCE) — no client secret, use None() auth method
  const client: oauth.Client = { client_id: input.clientId };
  // v3: validateAuthResponse 가 code+state 검증 후 URLSearchParams 반환.
  const callbackParams = oauth.validateAuthResponse(
    as,
    client,
    input.callbackUrl,
    input.expectedState,
  );
  const resp = await oauth.authorizationCodeGrantRequest(
    as,
    client,
    oauth.None(),
    callbackParams,
    input.redirectUri,
    input.code_verifier,
    insecureOpts as Parameters<typeof oauth.authorizationCodeGrantRequest>[6],
  );
  // v3: processAuthorizationCodeResponse handles OIDC when id_token is present
  const result = await oauth.processAuthorizationCodeResponse(as, client, resp, {
    expectedNonce: input.expectedNonce,
    requireIdToken: true,
  });
  const idClaims = oauth.getValidatedIdTokenClaims(result);
  if (!idClaims) {
    throw new Error("oidc error: id_token claims missing");
  }
  // jti 는 access_token (JWT) 의 claim — 서명을 확인한 뒤에만 읽는다(accessTokenJti).
  const jti = await accessTokenJti(result.access_token, issuerKeys(as), as.issuer);
  return {
    access_token: result.access_token,
    refresh_token: result.refresh_token ?? "",
    id_token: result.id_token ?? "",
    expires_in: result.expires_in ?? 300,
    jti,
    sub: idClaims.sub,
    roles: grantedRoles(idClaims),
  };
}

let _keys: { uri: string; keys: JWTVerifyGetKey } | null = null;

/**
 * IdP 서명 키 — 발견 문서의 `jwks_uri` 를 jose `createRemoteJWKSet` 로 읽는다. 모르는 `kid` 는
 * 마지막으로 받은 뒤 쿨다운이 지나야 다시 받고, 동시에 한 번만 받는다(jose `RemoteJWKSetOptions`). 두 값은
 * 루트 계약 `tools/token-verification.contract.json` 의 것이고 `scripts/guard/one-jwks-verifier.py` 가 맞춰 본다.
 */
function issuerKeys(as: oauth.AuthorizationServer): JWTVerifyGetKey {
  if (!as.jwks_uri) throw new Error("oidc: discovery document has no jwks_uri");
  if (_keys?.uri !== as.jwks_uri) {
    // tools/token-verification.contract.json: 모르는 kid 는 30 s 뒤에만 다시, 묶음은 300 s 동안 쓴다.
    _keys = {
      uri: as.jwks_uri,
      keys: createRemoteJWKSet(new URL(as.jwks_uri), {
        cooldownDuration: 30_000,
        cacheMaxAge: 300_000,
      }),
    };
  }
  return _keys.keys;
}

/**
 * access token 의 `jti` — 서명·발급자·만료를 확인한 뒤에만 읽는다. 거부 목록(`jti:deny:*`)과 감사 기록이 이
 * 값을 쓰므로, 서명을 보지 않고 payload 를 풀어 읽는 일은 없다.
 */
export async function accessTokenJti(
  accessToken: string,
  keys: JWTVerifyGetKey,
  issuer: string,
): Promise<string> {
  const { payload } = await jwtVerify(accessToken, keys, { issuer, algorithms: ["RS256"] });
  if (typeof payload.jti !== "string" || payload.jti.length === 0) {
    throw new Error(
      "oidc: access_token missing 'jti' claim — Zitadel app 의 Token Type 을 'JWT' 로 설정해야 함",
    );
  }
  return payload.jti;
}

/**
 * Zitadel 역할 주장 `urn:zitadel:iam:org:project:roles` 는 `{ 역할키: { 조직id: 도메인 } }` 객체다
 * (Zitadel 문서 「Claims」 — Reserved claims). 키 하나를 고르지 않고 모두 돌려준다: 관문은
 * `hasAnyRole` 로 "필요한 역할 중 하나라도 있나"만 묻는다. 순서는 객체 키 순서가 아니라 정렬이다.
 */
export function grantedRoles(claims: Record<string, unknown>): string[] {
  const roleClaim = claims["urn:zitadel:iam:org:project:roles"];
  if (typeof roleClaim !== "object" || roleClaim === null || Array.isArray(roleClaim)) return [];
  return Object.keys(roleClaim).sort();
}

/** 갱신 요청 하나를 기다리는 가장 긴 시간. 갱신 잠금(10초, session/refresh.ts)보다 짧아야 한다. */
const REFRESH_TIMEOUT_MS = 5_000;

/**
 * 발급자가 refresh token 을 거절했는가. 잠긴 계정에 Zitadel 은 `invalid_grant` 가 아니라 400 `invalid_request` 를
 * 주므로 글자로 고르지 않고, 연결 실패·5xx·429(다시 하면 되는 것)만 뺀다.
 */
export function refreshRefused(error: unknown): boolean {
  return error instanceof oauth.ResponseBodyError && error.status < 500 && error.status !== 429;
}

export async function refreshTokens(input: {
  issuer: string;
  clientId: string;
  refresh_token: string;
}): Promise<TokenResult> {
  const as = await discoverAs(input.issuer);
  const client: oauth.Client = { client_id: input.clientId };
  const resp = await oauth.refreshTokenGrantRequest(as, client, oauth.None(), input.refresh_token, {
    ...insecureOpts,
    signal: AbortSignal.timeout(REFRESH_TIMEOUT_MS),
  } as Parameters<typeof oauth.refreshTokenGrantRequest>[4]);
  const result = await oauth.processRefreshTokenResponse(as, client, resp);
  const idClaims = oauth.getValidatedIdTokenClaims(result);
  if (!idClaims) {
    throw new Error("refresh error: id_token claims missing");
  }
  const jti = await accessTokenJti(result.access_token, issuerKeys(as), as.issuer);
  return {
    access_token: result.access_token,
    refresh_token: result.refresh_token ?? "",
    id_token: result.id_token ?? "",
    expires_in: result.expires_in ?? 300,
    jti,
    sub: idClaims.sub,
    roles: grantedRoles(idClaims),
  };
}

/**
 * refresh token 을 IdP 에서 폐기한다(RFC 7009, oauth4webapi `revocationRequest`). 로그아웃 뒤에도 30일짜리
 * refresh token 이 IdP 에 살아 있지 않게 한다. 공개 클라이언트(PKCE)라 `client_id` 만 보낸다.
 */
export async function revokeRefreshToken(input: {
  issuer: string;
  clientId: string;
  refresh_token: string;
}): Promise<void> {
  const as = await discoverAs(input.issuer);
  const client: oauth.Client = { client_id: input.clientId };
  const resp = await oauth.revocationRequest(as, client, oauth.None(), input.refresh_token, {
    additionalParameters: { token_type_hint: "refresh_token" },
    ...(insecureOpts as Parameters<typeof oauth.revocationRequest>[4]),
  });
  await oauth.processRevocationResponse(resp);
}
