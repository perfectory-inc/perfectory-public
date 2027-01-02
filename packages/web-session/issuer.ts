import { createHash } from "node:crypto";
import { request } from "node:http";
import { createRemoteJWKSet, jwtVerify } from "jose";
import * as oauth from "oauth4webapi";
import type { Tokens } from "./store";

export interface IssuerSettings {
  readonly issuer: string;
  readonly clientId: string;
  /** Absent for a public client, which PKCE alone holds. */
  readonly clientSecret?: string | undefined;
  readonly redirectUri: string;
  readonly scope: readonly string[];
  readonly audiences: readonly string[];
  readonly askAgainAfterSeconds?: number | undefined;
  readonly readEmail: boolean;
  /** Zitadel's private name, for the question every call asks. */
  readonly privateAddress?: string | undefined;
}

export interface SignedIn extends Tokens {
  readonly person: string;
  readonly authTime: number;
  readonly email: string | null;
}

/** The person gave their credentials longer ago than this web takes. */
export class Stale extends Error {}
/** The issuer refused the refresh token: it ended, or the account may not sign in. */
export class Refused extends Error {}

/** Shorter than the time one request may renew a session for (store.ts). */
const TIMEOUT_MS = 5_000;
/** How long an access token is taken to live when the issuer does not say. */
const DEFAULT_LIFETIME = 300;
const ROLES = "urn:zitadel:iam:org:project:roles";

export const nowSeconds = (): number => Math.floor(Date.now() / 1000);

/** The project roles a token, or its introspection, names: `{ role: { organization: domain } }`. */
export function rolesOf(claims: Readonly<Record<string, unknown>>): string[] {
  const roles = claims[ROLES];
  return typeof roles === "object" && roles !== null && !Array.isArray(roles)
    ? Object.keys(roles).sort()
    : [];
}

/**
 * Sends to `address` what is meant for the issuer. Zitadel answers by the host its issuer has, and `fetch` does not let a
 * caller name another host than the one it calls.
 */
function through(address: string): typeof fetch {
  return (input, init) =>
    new Promise((resolve, reject) => {
      const meant = new URL(String(input));
      const headers = Object.fromEntries(new Headers(init?.headers));
      const sent = request(
        new URL(meant.pathname + meant.search, address),
        {
          // A Zitadel that stops ends the connections kept to it unannounced, under a question that is on its way.
          agent: false,
          method: init?.method ?? "GET",
          headers: { ...headers, host: meant.host, "x-forwarded-proto": "https" },
          ...(init?.signal && { signal: init.signal }),
        },
        (answer) => {
          const parts: Buffer[] = [];
          answer.on("data", (part: Buffer) => parts.push(part));
          answer.on("error", reject);
          answer.on("end", () => {
            const { statusCode = 502, headers: given } = answer;
            const type = given["content-type"];
            const body = Buffer.concat(parts);
            resolve(
              new Response(body.length > 0 ? body : null, {
                status: statusCode,
                ...(type && { headers: { "content-type": type } }),
              }),
            );
          });
        },
      );
      sent.on("error", reject);
      sent.end(init?.body == null ? undefined : String(init.body));
    });
}

export class Issuer {
  private readonly client: oauth.Client;
  private readonly authentication: oauth.ClientAuth;
  private found: {
    as: oauth.AuthorizationServer;
    keys: ReturnType<typeof createRemoteJWKSet>;
  } | null = null;

  constructor(private readonly settings: IssuerSettings) {
    this.client = {
      client_id: settings.clientId,
      id_token_signed_response_alg: "RS256",
    };
    this.authentication = settings.clientSecret
      ? oauth.ClientSecretBasic(settings.clientSecret)
      : oauth.None();
  }

  /** What each call to the issuer is sent with; plain http is for an issuer that is itself named by it. */
  private options() {
    return {
      signal: AbortSignal.timeout(TIMEOUT_MS),
      [oauth.allowInsecureRequests]: this.settings.issuer.startsWith("http:"),
    };
  }

  private async discover() {
    if (this.found) return this.found;
    const issuer = new URL(this.settings.issuer);
    const answer = await oauth.discoveryRequest(issuer, { ...this.options(), algorithm: "oidc" });
    const as = await oauth.processDiscoveryResponse(issuer, answer);
    if (!as.jwks_uri) throw new Error("the discovery document names no jwks_uri");
    // The same two values in every area's verifier (tools/semgrep/rules/one-jwks-verifier.yml).
    const keys = createRemoteJWKSet(new URL(as.jwks_uri), {
      cooldownDuration: 30_000,
      cacheMaxAge: 300_000,
    });
    this.found = { as, keys };
    return this.found;
  }

  async authorize(askAgain: boolean) {
    const { as } = await this.discover();
    if (!as.authorization_endpoint) throw new Error("the issuer names no authorization endpoint");
    const verifier = oauth.generateRandomCodeVerifier();
    const state = oauth.generateRandomState();
    const nonce = oauth.generateRandomNonce();
    const location = new URL(as.authorization_endpoint);
    const { clientId, redirectUri, scope, askAgainAfterSeconds } = this.settings;
    const query = {
      response_type: "code",
      client_id: clientId,
      redirect_uri: redirectUri,
      scope: ["openid", ...scope].join(" "),
      code_challenge: await oauth.calculatePKCECodeChallenge(verifier),
      code_challenge_method: "S256",
      state,
      nonce,
      ...(askAgainAfterSeconds !== undefined && { max_age: String(askAgainAfterSeconds) }),
      ...(askAgain && { prompt: "login" }),
    };
    for (const [name, value] of Object.entries(query)) location.searchParams.set(name, value);
    return { location: location.href, verifier, state, nonce };
  }

  /** Trades the callback's code for tokens, and signs the person in only when the ID token holds. */
  async exchange(
    callback: URL,
    state: string,
    sent: { verifier: string; nonce: string },
  ): Promise<SignedIn> {
    const { as } = await this.discover();
    const { redirectUri, askAgainAfterSeconds, readEmail } = this.settings;
    const code = oauth.validateAuthResponse(as, this.client, callback, state);
    const answer = await oauth.authorizationCodeGrantRequest(
      as,
      this.client,
      this.authentication,
      code,
      redirectUri,
      sent.verifier,
      this.options(),
    );
    const given = await oauth
      .processAuthorizationCodeResponse(as, this.client, answer, {
        expectedNonce: sent.nonce,
        requireIdToken: true,
        ...(askAgainAfterSeconds !== undefined && { maxAge: askAgainAfterSeconds }),
      })
      .catch((error: unknown) => {
        const { cause } = error as { cause?: { claim?: unknown } };
        throw cause?.claim === "auth_time" ? new Stale() : error;
      });
    const idToken = given.id_token;
    if (!idToken) throw new Error("the token response carries no ID token");
    await this.verifyIdToken(idToken, given.access_token);
    const tokens = await this.tokens(given);
    const claims = oauth.getValidatedIdTokenClaims(given);
    const person = String(claims?.sub);
    if (tokens.person !== person) throw new Error("the two tokens name two people");
    return {
      ...tokens,
      // Unsaid, it is before any change of the password.
      authTime: claims?.auth_time ?? 0,
      email: readEmail ? await this.email(given.access_token, person) : null,
    };
  }

  /** What the library leaves to its caller: the signature, any other audience, and the access token's hash. */
  private async verifyIdToken(idToken: string, accessToken: string): Promise<void> {
    const { as, keys } = await this.discover();
    const { clientId, audiences } = this.settings;
    const { payload } = await jwtVerify(idToken, keys, {
      issuer: as.issuer,
      audience: clientId,
      algorithms: ["RS256"],
    });
    const known = new Set([clientId, ...audiences]);
    if (![payload.aud].flat().every((audience) => known.has(String(audience))))
      throw new Error("the ID token names an audience this web does not trust");
    const half = createHash("sha256").update(accessToken).digest().subarray(0, 16);
    if (payload.at_hash !== undefined && payload.at_hash !== half.toString("base64url"))
      throw new Error("the access token is not the one the ID token was issued with");
  }

  private async email(accessToken: string, person: string): Promise<string | null> {
    const { as } = await this.discover();
    const answer = await oauth.userInfoRequest(as, this.client, accessToken, this.options());
    return (await oauth.processUserInfoResponse(as, this.client, person, answer)).email ?? null;
  }

  private async tokens(given: oauth.TokenEndpointResponse): Promise<Tokens & { person: string }> {
    const { as, keys } = await this.discover();
    const { payload } = await jwtVerify(given.access_token, keys, {
      issuer: as.issuer,
      algorithms: ["RS256"],
    });
    return {
      person: String(payload.sub),
      accessToken: given.access_token,
      accessEnds: nowSeconds() + (given.expires_in ?? DEFAULT_LIFETIME),
      claims: payload,
      refreshToken: given.refresh_token ?? null,
      idToken: given.id_token ?? null,
    };
  }

  /** New tokens for a refresh token. `Refused` when the issuer will not; any other error may pass. */
  async renew(refreshToken: string, person: string): Promise<Tokens> {
    const { as, keys } = await this.discover();
    // Before the refresh token is spent: a token whose signature cannot be checked would be lost with it.
    if (!keys.fresh) await keys.reload();
    const answer = await oauth.refreshTokenGrantRequest(
      as,
      this.client,
      this.authentication,
      refreshToken,
      this.options(),
    );
    const given = await oauth
      .processRefreshTokenResponse(as, this.client, answer)
      .catch((error: unknown) => {
        // Zitadel answers `invalid_request`, not `invalid_grant`, for a locked account: whatever it says of the request
        // is a refusal, and what it says of itself, of its load or of this web's own secret is not.
        const refused =
          error instanceof oauth.ResponseBodyError &&
          error.status < 500 &&
          error.status !== 429 &&
          !["server_error", "temporarily_unavailable", "invalid_client"].includes(error.error);
        throw refused ? new Refused(error.error) : error;
      });
    const { person: named, ...tokens } = await this.tokens(given);
    if (named !== person) throw new Refused("the new token names another person");
    return tokens;
  }

  /** The roles the token's account holds now, or null when the token no longer stands. */
  async standing(accessToken: string): Promise<string[] | null> {
    const { as } = await this.discover();
    const { privateAddress } = this.settings;
    const answer = await oauth.introspectionRequest(
      as,
      this.client,
      this.authentication,
      accessToken,
      {
        ...this.options(),
        ...(privateAddress && { [oauth.customFetch]: through(privateAddress) }),
      },
    );
    const said = await oauth.processIntrospectionResponse(as, this.client, answer);
    return said.active ? rolesOf(said) : null;
  }

  async revoke(refreshToken: string): Promise<void> {
    const { as } = await this.discover();
    const answer = await oauth.revocationRequest(
      as,
      this.client,
      this.authentication,
      refreshToken,
      { ...this.options(), additionalParameters: { token_type_hint: "refresh_token" } },
    );
    await oauth.processRevocationResponse(answer);
  }

  /**
   * Ends the issuer's own session, the one the ID token names. This server asks, so no browser carries a token in an
   * address. Zitadel sends whoever asks back to `backTo` only once that session has ended.
   */
  async endSession(idToken: string | null, backTo: string): Promise<void> {
    const { as } = await this.discover();
    if (!as.end_session_endpoint || !idToken) throw new Error("no session of the issuer's to end");
    const { status, headers } = await fetch(as.end_session_endpoint, {
      method: "POST",
      body: new URLSearchParams({
        client_id: this.settings.clientId,
        id_token_hint: idToken,
        post_logout_redirect_uri: backTo,
      }),
      redirect: "manual",
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    if (headers.get("location") !== backTo)
      throw new Error(`the issuer answered ${status} and did not end its session`);
  }

  /** Where a browser ends the issuer's session itself, when this server could not. */
  async signOutPage(backTo: string): Promise<string | null> {
    const { as } = await this.discover();
    if (!as.end_session_endpoint) return null;
    const location = new URL(as.end_session_endpoint);
    location.searchParams.set("client_id", this.settings.clientId);
    location.searchParams.set("post_logout_redirect_uri", backTo);
    return location.href;
  }
}
