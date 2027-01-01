import { createHash, randomUUID } from "node:crypto";
import { createServer, type IncomingMessage } from "node:http";
import type { AddressInfo } from "node:net";
import { exportJWK, generateKeyPair, jwtVerify, SignJWT } from "jose";

export const CLIENT = "web-test-client";
export const SECRET = "web-test-secret";
export const PROJECT = "999990000000000001";
export const ORG = "999990000000000002";
export const PERSON = "999990000000000042";
export const ROLES = "urn:zitadel:iam:org:project:roles";

/** How the next ID token is made. */
export type IdToken =
  | "genuine"
  | "other-nonce"
  | "stranger-key"
  | "foreign-audience"
  | "expired"
  | "missing"
  | "stale"
  | "other-access-token";

// Made for each run: no private key is committed. The stranger's carries the issuer's key id and is never published.
const ours = await generateKeyPair("RS256", { extractable: true });
const stranger = await generateKeyPair("RS256");

const roleClaim = (roles: readonly string[]) =>
  Object.fromEntries(roles.map((role) => [role, { [ORG]: "staff.example.test" }]));

/** Whether a request carries the client's own name and secret, each form-encoded (RFC 6749 §2.3.1): a public one's, its name. */
function known(
  { method, headers }: IncomingMessage,
  form: URLSearchParams,
  open: boolean,
): boolean {
  if (open)
    return method !== "POST" || (!headers.authorization && form.get("client_id") === CLIENT);
  const [, given = ""] = headers.authorization?.split("Basic ") ?? [];
  const sent = Buffer.from(given, "base64").toString().split(":").map(decodeURIComponent);
  return method !== "POST" || sent.join(":") === `${CLIENT}:${SECRET}`;
}

/** Zitadel as far as one web's sign-in sees it: each refresh token works once, and a renewal replaces the access token. */
export async function fakeIssuer() {
  const issuer = {
    base: "",
    challenge: "",
    nonce: "",
    kind: "genuine" as IdToken,
    /** How long the next access token lives. */
    lifetime: 3600,
    /** Whether the client is one without a secret. */
    publicClient: false,
    roles: ["Admin"] as string[],
    staffName: undefined as string | undefined,
    /** When the person gave their credentials (epoch seconds), when not just now. */
    authTime: null as number | null,
    /** Whether its signing keys cannot be read. */
    keysDown: false,
    /** Whether the account was turned off. */
    off: false,
    /** What a refresh answers instead, when set. */
    refusal: null as [number, string] | null,
    access: "",
    refresh: "",
    revoked: [] as string[],
    /** The people whose session here was ended. */
    ended: [] as string[],
    /** Whether it asks the person which session to end, and ends none by itself. */
    asksWhich: false,
    /** The hosts a token was asked about at. */
    asked: [] as (string | undefined)[],
    /** How many times a refresh was asked for. */
    asks: 0,
    /** Held up until this is done, when set: what happens to a session in the middle of a refresh. */
    pause: null as (() => Promise<void>) | null,
    /** Notes what an authorization address asks for, as the issuer keeps it for the code. */
    visit(location: string) {
      const query = new URL(location).searchParams;
      issuer.challenge = query.get("code_challenge") ?? "";
      issuer.nonce = query.get("nonce") ?? "";
      return query;
    },
    close: () => new Promise((done) => server.close(done)),
  };

  const signed = (claims: Record<string, unknown>, key = ours.privateKey) =>
    new SignJWT(claims).setProtectedHeader({ alg: "RS256", kid: "issuer-key" }).sign(key);

  async function tokens() {
    const now = Math.floor(Date.now() / 1000);
    issuer.access = await signed({
      iss: issuer.base,
      sub: PERSON,
      jti: randomUUID(),
      exp: now + 3600,
      [ROLES]: roleClaim(issuer.roles),
      ...(issuer.staffName && {
        "urn:zitadel:iam:user:metadata": {
          staff_name: Buffer.from(issuer.staffName).toString("base64url"),
        },
      }),
    });
    issuer.refresh = randomUUID();
    return {
      access_token: issuer.access,
      token_type: "Bearer",
      refresh_token: issuer.refresh,
      expires_in: issuer.lifetime,
    };
  }

  function idToken(accessToken: string) {
    const { kind } = issuer;
    const now = Math.floor(Date.now() / 1000);
    const hashed = kind === "other-access-token" ? "another" : accessToken;
    const claims = {
      iss: issuer.base,
      sub: PERSON,
      aud: [CLIENT, PROJECT, ...(kind === "foreign-audience" ? ["another-application"] : [])],
      azp: CLIENT,
      iat: now,
      exp: kind === "expired" ? now - 300 : now + 3600,
      auth_time: kind === "stale" ? now - 13 * 3600 : (issuer.authTime ?? now),
      nonce: kind === "other-nonce" ? "another-sign-in" : issuer.nonce,
      at_hash: createHash("sha256").update(hashed).digest().subarray(0, 16).toString("base64url"),
    };
    return signed(claims, kind === "stranger-key" ? stranger.privateKey : ours.privateKey);
  }

  async function code(form: URLSearchParams) {
    const verifier = form.get("code_verifier") ?? "";
    const challenge = createHash("sha256").update(verifier).digest("base64url");
    if (form.get("code") !== "code-ok" || challenge !== issuer.challenge)
      return [400, { error: "invalid_grant" }] as const;
    const given = await tokens();
    if (issuer.kind === "missing") return [200, given] as const;
    return [200, { ...given, id_token: await idToken(given.access_token) }] as const;
  }

  async function renewed(form: URLSearchParams) {
    issuer.asks += 1;
    await issuer.pause?.();
    if (issuer.refusal) return [issuer.refusal[0], { error: issuer.refusal[1] }] as const;
    if (issuer.off || form.get("refresh_token") !== issuer.refresh)
      return [400, { error: "invalid_request" }] as const;
    issuer.lifetime = 3600;
    return [200, await tokens()] as const;
  }

  async function keys() {
    if (issuer.keysDown) return [500, {}] as const;
    const key = { ...(await exportJWK(ours.publicKey)), kid: "issuer-key", alg: "RS256" };
    return [200, { keys: [key] }] as const;
  }

  /** Where whoever asks to end a session is sent: back once it ended, else to the login pages. */
  async function afterEnding(form: URLSearchParams) {
    const token = form.get("id_token_hint");
    if (issuer.asksWhich || !token) return `${issuer.base}/ui/v2/login/logout`;
    issuer.ended.push(String((await jwtVerify(token, ours.publicKey)).payload.sub));
    return form.get("post_logout_redirect_uri") ?? issuer.base;
  }

  async function answer(req: IncomingMessage, form: URLSearchParams) {
    const { base } = issuer;
    if (!known(req, form, issuer.publicClient)) return [401, { error: "invalid_client" }] as const;
    switch (req.url) {
      case "/.well-known/openid-configuration":
        return [
          200,
          {
            issuer: base,
            authorization_endpoint: `${base}/oauth/v2/authorize`,
            token_endpoint: `${base}/oauth/v2/token`,
            userinfo_endpoint: `${base}/oidc/v1/userinfo`,
            end_session_endpoint: `${base}/oidc/v1/end_session`,
            introspection_endpoint: `${base}/oauth/v2/introspect`,
            revocation_endpoint: `${base}/oauth/v2/revoke`,
            jwks_uri: `${base}/oauth/v2/keys`,
          },
        ] as const;
      case "/oauth/v2/keys":
        return keys();
      case "/oauth/v2/token":
        return form.get("grant_type") === "refresh_token" ? renewed(form) : code(form);
      case "/oauth/v2/introspect":
        issuer.asked.push(req.headers.host);
        // A replaced token and an account turned off no longer stand, and the roles are the account's, not the token's.
        return issuer.off || form.get("token") !== issuer.access
          ? ([200, { active: false }] as const)
          : ([200, { active: true, [ROLES]: roleClaim(issuer.roles) }] as const);
      case "/oauth/v2/revoke":
        issuer.revoked.push(form.get("token") ?? "");
        return [200, {}] as const;
      case "/oidc/v1/userinfo":
        return req.headers.authorization === `Bearer ${issuer.access}`
          ? ([200, { sub: PERSON, email: "steward@example.test" }] as const)
          : ([401, {}] as const);
      default:
        return [404, {}] as const;
    }
  }

  const server = createServer(async (req, res) => {
    const parts: Buffer[] = [];
    for await (const part of req) parts.push(part as Buffer);
    const form = new URLSearchParams(Buffer.concat(parts).toString());
    // The one address that asks for no client's secret.
    if (req.url === "/oidc/v1/end_session")
      return res.writeHead(302, { location: await afterEnding(form) }).end();
    const [status, body] = await answer(req, form);
    return res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(body));
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  issuer.base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  return issuer;
}
