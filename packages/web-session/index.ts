import { randomBytes, timingSafeEqual } from "node:crypto";
import { setTimeout as wait } from "node:timers/promises";
import type { JWTPayload } from "jose";
import { Issuer, nowSeconds, Refused, rolesOf, type SignedIn, Stale } from "./issuer";
import {
  type Database,
  type Held,
  hashOf,
  type Pending,
  type Row,
  type SignedInBrowser,
  Store,
  type Tokens,
} from "./store";

export { rolesOf } from "./issuer";
export type { SignedInBrowser } from "./store";

export interface Settings {
  /** This web's own origin: its callback, its cookies' names and which writes are its own follow from it. */
  readonly origin: string;
  readonly callbackPath: string;
  readonly issuer: string;
  readonly clientId: string;
  /** Absent for a public client. */
  readonly clientSecret?: string | undefined;
  /** Besides `openid`. */
  readonly scope: readonly string[];
  /** Whom an ID token may be for besides this client; one for anybody else signs nobody in. */
  readonly audiences?: readonly string[];
  readonly sameSite: "Strict" | "Lax";
  /** How long a session lives from its sign-in, used or not. */
  readonly lifetimeSeconds: number;
  /** Whoever gave their credentials longer ago is asked for them again; absent, the issuer's word is enough. */
  readonly askAgainAfterSeconds?: number;
  /**
   * Has every `open` ask the issuer what the token still stands for, so an account turned off or a role taken away holds
   * from the next request. `address` is the issuer's private name: its public way in counts requests by address.
   */
  readonly confirm?: { readonly address?: string | undefined };
  /** Reads the person's mail address as they sign in. */
  readonly readEmail?: boolean;
  /**
   * When the person's password last changed. Whoever gave their credentials before it is asked for them again as they sign
   * in, and their session ends when its tokens are next renewed.
   */
  readonly passwordChangedAt?: (accessToken: string, signal: AbortSignal) => Promise<Date | null>;
  readonly db: Database;
}

/** One person signed in, for the server alone: of these a page may be given all but `accessToken` and `claims`. */
export interface Session {
  readonly person: string;
  readonly email: string | null;
  /** What each write of this session's pages carries in `CSRF_HEADER`. */
  readonly csrf: string;
  readonly endsAt: Date;
  readonly accessToken: string;
  /** What the access token says, its signature checked when it came. */
  readonly claims: JWTPayload;
}

export type SignIn = { readonly cookies: readonly string[] } & (
  | { readonly outcome: "signed-in"; readonly session: Session; readonly returnTo: string }
  /** Start again with `askAgain`: the credentials were given too long ago. */
  | { readonly outcome: "ask-again"; readonly returnTo: string }
  /** No such sign-in is under way in this browser. */
  | { readonly outcome: "gone" }
  | { readonly outcome: "refused"; readonly returnTo: string }
);

export type Opened =
  | { readonly state: "open"; readonly session: Session }
  | { readonly state: "signed-out" }
  /** The account holds no role any more; the session stays. */
  | { readonly state: "no-role" }
  /** The issuer could not say; the session stays and the request may be tried again. */
  | { readonly state: "unavailable" };

export const CSRF_HEADER = "x-csrf";

/** A token with less than this left is renewed before it is used. */
const MARGIN_SECONDS = 60;
const PENDING_SECONDS = 600;
/** How long a request waits for another to renew the session before it answers with what is there. */
const WAIT_MS = 10_000;
const PASSWORD_TIMEOUT_MS = 3_000;

const secret = (): string => randomBytes(32).toString("base64url");

function same(a: string, b: string): boolean {
  const [x, y] = [Buffer.from(a), Buffer.from(b)];
  return x.length === y.length && timingSafeEqual(x, y);
}

/** What went wrong, without the answer the library hangs on its errors: that may hold tokens. */
function said(error: unknown): string {
  if (!(error instanceof Error)) return "unknown";
  const { code } = error as { code?: unknown };
  return `${error.name}: ${error.message}${typeof code === "string" ? ` (${code})` : ""}`;
}

function cookieIn(request: Request, name: string): string | undefined {
  const pairs = (request.headers.get("cookie") ?? "").split(";");
  const pair = pairs.map((each) => each.trim()).find((each) => each.startsWith(`${name}=`));
  return pair?.slice(name.length + 1);
}

function sessionOf(row: Row): Session {
  const { email, csrf, accessToken, claims } = row.held;
  return { person: row.person, email, csrf, endsAt: row.endsAt, accessToken, claims };
}

/** Signs people in and out of one web, and keeps their tokens on its server. */
export function webSession(settings: Settings) {
  const { origin, callbackPath, sameSite, lifetimeSeconds, confirm, passwordChangedAt } = settings;
  const store = new Store(settings.db);
  const issuer = new Issuer({
    issuer: settings.issuer,
    clientId: settings.clientId,
    clientSecret: settings.clientSecret,
    redirectUri: new URL(callbackPath, origin).href,
    scope: settings.scope,
    audiences: settings.audiences ?? [],
    askAgainAfterSeconds: settings.askAgainAfterSeconds,
    readEmail: settings.readEmail ?? false,
    privateAddress: confirm?.address,
  });

  // A browser takes a prefixed name from a secure address alone, which a developer's own machine is not.
  const secure = origin.startsWith("https:");
  const cookieName = secure ? "__Host-session" : "session";
  const signInCookieName = secure ? "__Host-sign-in" : "sign-in";
  const sessionCookie = (value: string, seconds: number) =>
    `${cookieName}=${value}; Path=/; HttpOnly; Secure; SameSite=${sameSite}; Max-Age=${seconds}`;
  // Lax whatever the web's own: the issuer sends the browser back from another site. Every path: the web's own login page
  // reads it (`startedFrom`).
  const signInCookie = (value: string, seconds: number) =>
    `${signInCookieName}=${value}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=${seconds}`;

  /** Takes the session's cookie from a browser. */
  const signedOutCookie = sessionCookie("", 0);

  async function startSignIn(asked: { returnTo: string; askAgain?: boolean }) {
    const { returnTo, askAgain = false } = asked;
    const { location, state, verifier, nonce } = await issuer.authorize(askAgain);
    const browser = secret();
    await store.begin(state, browser, { verifier, nonce, returnTo, asked: askAgain });
    return { location, cookies: [signInCookie(browser, PENDING_SECONDS)] };
  }

  /** Where the sign-in under way in this browser goes back to; `browser` is the value of `signInCookieName`. */
  const startedFrom = async (browser: string | undefined): Promise<string | undefined> =>
    browser ? store.returnTo(browser) : undefined;

  /** Whether the password changed after the person gave their credentials, which `auth_time` says in whole seconds. */
  async function outdated(authTime: number, accessToken: string): Promise<boolean> {
    const signal = AbortSignal.timeout(PASSWORD_TIMEOUT_MS);
    const changed = await passwordChangedAt?.(accessToken, signal);
    return changed ? Math.floor(changed.getTime() / 1000) > authTime : false;
  }

  /** The person the callback signs in, or why not. */
  async function exchange(url: URL, state: string, pending: Pending) {
    let given: SignedIn | null = null;
    try {
      given = await issuer.exchange(url, state, pending);
      if (await outdated(given.authTime, given.accessToken))
        throw new Stale("the password changed after the credentials were given");
      return given;
    } catch (error) {
      await revoke(given?.refreshToken ?? null);
      if (error instanceof Stale && !pending.asked) return "ask-again";
      console.error("[session] a sign-in was refused:", said(error));
      return "refused";
    }
  }

  async function open(
    person: SignedIn,
    browser: string | null,
  ): Promise<{ row: Row; cookie: string }> {
    const cookie = secret();
    const { person: who, ...tokens } = person;
    const held: Held = { ...tokens, csrf: secret() };
    return { row: await store.insert(cookie, who, held, lifetimeSeconds, browser), cookie };
  }

  async function finishSignIn(request: Request): Promise<SignIn> {
    const url = new URL(request.url);
    const state = url.searchParams.get("state");
    const browser = cookieIn(request, signInCookieName);
    // It binds one sign-in alone, however that ends.
    const spent = signInCookie("", 0);
    const pending = state ? await store.finish(state) : null;
    // The sign-in is spent either way, so a link carried to another browser cannot be tried twice.
    if (!state || !pending || !browser || !same(hashOf(browser), pending.browser))
      return { outcome: "gone", cookies: [spent] };
    const { returnTo } = pending.held;
    const signedIn = await exchange(url, state, pending.held);
    if (typeof signedIn === "string") return { outcome: signedIn, returnTo, cookies: [spent] };
    const { row, cookie } = await open(signedIn, request.headers.get("user-agent"));
    return {
      outcome: "signed-in",
      session: sessionOf(row),
      returnTo,
      cookies: [spent, sessionCookie(cookie, lifetimeSeconds)],
    };
  }

  /** The session of a cookie as it stands in the table; the issuer is not asked. */
  async function read(cookie: string | undefined): Promise<Session | null> {
    const row = cookie ? await store.get(hashOf(cookie)) : null;
    return row && sessionOf(row);
  }

  const usable = ({ held }: Row, rejected: string | undefined, margin = MARGIN_SECONDS) =>
    held.accessToken !== rejected && held.accessEnds > nowSeconds() + margin;

  async function revoke(refreshToken: string | null): Promise<void> {
    if (!refreshToken) return;
    await issuer.revoke(refreshToken).catch((error: unknown) => {
      console.error("[session] a refresh token was not revoked:", said(error));
    });
  }

  const opened = (row: Row): Opened => ({ state: "open", session: sessionOf(row) });

  /** New tokens for a session, or null when it may have none: the issuer refused, or its password is an older one. */
  async function mint(row: Row): Promise<Tokens | null> {
    const { person, held } = row;
    if (!held.refreshToken) return null;
    const given = await issuer.renew(held.refreshToken, person).catch((error: unknown) => {
      if (error instanceof Refused) return null;
      throw error;
    });
    if (!given) return null;
    const tokens = {
      ...given,
      refreshToken: given.refreshToken ?? held.refreshToken,
      idToken: given.idToken ?? held.idToken,
    };
    try {
      if (!(await outdated(held.authTime, tokens.accessToken))) return tokens;
    } catch (error) {
      // The old refresh token is spent, so the new one is kept; the access token opens nothing until this is answered.
      if (!(await store.renew(row, { ...tokens, accessEnds: 0 })))
        await revoke(tokens.refreshToken);
      throw error;
    }
    await revoke(tokens.refreshToken);
    return null;
  }

  /** Renews the tokens of a session this request has claimed. */
  async function renewClaimed(row: Row): Promise<Opened> {
    const { held } = row;
    const tokens = await mint(row);
    if (tokens) {
      const renewed = await store.renew(row, tokens);
      if (renewed) return opened(renewed);
      // The session was ended meanwhile: what was minted for it ends too.
      await revoke(tokens.refreshToken);
    }
    // Whoever claimed the session after this request's time ran out may have renewed it first.
    const latest = await store.get(row.id);
    if (latest && latest.held.accessToken !== held.accessToken) return opened(latest);
    const ended = await store.take(row.id);
    await revoke(ended?.held.refreshToken ?? null);
    return { state: "signed-out" };
  }

  /** The session once this request may renew it (`mine`), another has, or the wait is over; null when it is gone. */
  async function claimed(id: string, rejected: string | undefined) {
    for (const until = Date.now() + WAIT_MS; ; await wait(100)) {
      const mine = await store.claim(id);
      const row = mine ?? (await store.get(id));
      if (!row) return null;
      if (mine || usable(row, rejected) || Date.now() >= until) return { row, mine: mine !== null };
    }
  }

  /** The session with a token that is not `rejected` and has time left. One request at a time renews it. */
  async function renewed(id: string, rejected?: string): Promise<Opened> {
    const found = await claimed(id, rejected);
    if (!found) return { state: "signed-out" };
    const { row, mine } = found;
    try {
      if (mine && !usable(row, rejected)) return await renewClaimed(row);
    } catch (error) {
      console.error("[session] tokens were not renewed; the session stays:", said(error));
    } finally {
      if (mine) await store.release(id);
    }
    return usable(row, rejected, 0) ? opened(row) : { state: "unavailable" };
  }

  /** What the issuer says of the session's token now: open, renewed when its roles are others, or over. */
  async function confirmed(id: string, now: Opened): Promise<Opened> {
    if (now.state !== "open") return now;
    const { accessToken, claims } = now.session;
    const roles = await issuer.standing(accessToken);
    if (roles?.length === 0) return { state: "no-role" };
    if (roles && roles.join(" ") === rolesOf(claims).join(" ")) return now;
    // An account turned off has its renewal refused, which ends the session; a token another request has just replaced
    // finds the new one.
    return renewed(id, accessToken);
  }

  /**
   * The session of a cookie with a token to call a service with. `rejected` is the token a service has just refused: it is
   * renewed though it has time left.
   */
  async function openSession(cookie: string | undefined, rejected?: string): Promise<Opened> {
    if (!cookie) return { state: "signed-out" };
    const id = hashOf(cookie);
    const row = await store.get(id);
    if (!row) return { state: "signed-out" };
    const now = usable(row, rejected) ? opened(row) : await renewed(id, rejected);
    if (!confirm) return now;
    try {
      return await confirmed(id, now);
    } catch (error) {
      console.error("[session] the issuer did not say what a token stands for:", said(error));
      return { state: "unavailable" };
    }
  }

  /** Whether a write comes from this web's own pages: from no other origin, with the session's CSRF value. */
  function isOwnWrite(request: Request, session: Session): boolean {
    const from = request.headers.get("origin");
    const echoed = request.headers.get(CSRF_HEADER);
    return (from === null || from === origin) && echoed !== null && same(echoed, session.csrf);
  }

  /** Signs this browser out, here and at the issuer. `location` is the issuer's own page, when it did not end its session. */
  async function end(cookie: string | undefined) {
    const row = cookie ? await store.take(hashOf(cookie)) : null;
    const cookies = [signedOutCookie];
    if (!row) return { session: null, location: null, cookies };
    await revoke(row.held.refreshToken);
    const backTo = new URL("/", origin).href;
    const location = await issuer.endSession(row.held.idToken, backTo).then(
      () => null,
      (error: unknown) => {
        console.error("[session] signed out here alone:", said(error));
        return issuer.signOutPage(backTo).catch(() => null);
      },
    );
    return { session: sessionOf(row), location, cookies };
  }

  /** Signs a person out of every browser: the next request of each is refused. Answers how many there were. */
  async function endAll(person: string): Promise<number> {
    const rows = await store.takeAll(person);
    await Promise.all(rows.map(({ held }) => revoke(held.refreshToken)));
    return rows.length;
  }

  /** The browsers the person of `cookie` is signed in with, the last used first; `here` is the one that asks. */
  async function browsers(
    cookie: string,
    person: string,
  ): Promise<(SignedInBrowser & { readonly here: boolean })[]> {
    const here = hashOf(cookie);
    return (await store.of(person)).map((each) => ({ ...each, here: each.id === here }));
  }

  /** Signs `person` out of the browser `id` names: its next request is refused. False when they have no such one. */
  async function endOne(person: string, id: string): Promise<boolean> {
    const row = await store.take(id, person);
    await revoke(row?.held.refreshToken ?? null);
    return row !== null;
  }

  return {
    cookieName,
    signInCookieName,
    signedOutCookie,
    startSignIn,
    startedFrom,
    finishSignIn,
    read,
    open: openSession,
    isOwnWrite,
    end,
    endAll,
    endOne,
    browsers,
    /** Deletes what has ended; every reader already takes it as absent. */
    sweep: () => store.sweep(),
  };
}

export type WebSession = ReturnType<typeof webSession>;
