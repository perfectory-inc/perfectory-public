import { randomUUID } from "node:crypto";
import { rolesOf, type Session, webSession } from "@perfectory/web-session";
import { once } from "es-toolkit";
import { cookies, headers as requestHeaders } from "next/headers";
import { Pool } from "pg";
import type { SessionInfo } from "../api/client";
import { type Right, RIGHTS } from "../lib/routes";
import { asStaff } from "./services";
import { settings } from "./settings";

const TWELVE_HOURS = 12 * 60 * 60;
/** A page does not wait longer than this for its menus. */
const RIGHTS_WITHIN_MS = 3_000;

/** When the person last set their password, by the identity service. Whoever it does not know as staff has just changed
 * theirs, as far as a session goes. */
async function passwordChangedAt(token: string, signal: AbortSignal): Promise<Date | null> {
  const answer = await fetch(`${settings().identity}/identity/v1/staff/password`, {
    headers: { authorization: `Bearer ${token}` },
    signal,
  });
  if (answer.status === 401 || answer.status === 404) return new Date();
  if (!answer.ok) throw new Error(`the identity service answered ${answer.status} about a password`);
  const { changed_at } = (await answer.json()) as { changed_at: string | null };
  return changed_at ? new Date(changed_at) : null;
}

/** The staff's sign-in and sessions. */
export const staff = once(() => {
  const { origin, issuer, issuerInternal, project, organization, clientId, clientSecret, database } = settings();
  // Each use is one statement, never held across a wait: four are the login's share of the database's connections.
  // Without the limit a request waits for one forever.
  const pool = new Pool({ connectionString: database, max: 3, connectionTimeoutMillis: 3_000 });
  // An idle connection's end would otherwise stop the server; the next statement opens another.
  pool.on("error", (error) => console.warn("[db] an idle connection ended:", error.message));
  return webSession({
    origin,
    callbackPath: "/auth/callback",
    issuer,
    clientId,
    clientSecret,
    scope: [
      "profile",
      "email",
      "offline_access",
      `urn:zitadel:iam:org:project:id:${project}:aud`,
      `urn:zitadel:iam:org:id:${organization}`,
      // The name an administrator gave (foundation-api staff_accounts).
      "urn:zitadel:iam:user:metadata",
    ],
    audiences: [project],
    sameSite: "Lax",
    lifetimeSeconds: TWELVE_HOURS,
    askAgainAfterSeconds: TWELVE_HOURS,
    confirm: { address: issuerInternal },
    readEmail: true,
    passwordChangedAt,
    db: pool,
  });
});

/** A person's session, as the screens may know it. */
function known(session: Session): SessionInfo {
  const { staff_name } = session.claims;
  return {
    sub: session.person,
    name: typeof staff_name === "string" ? staff_name : "",
    email: session.email ?? "",
    roles: [...rolesOf(session.claims)],
    csrf: session.csrf,
    gongzzang: settings().gongzzang,
    photos: settings().photoOrigin,
    ends_in_seconds: Math.max(0, Math.floor((session.endsAt.getTime() - Date.now()) / 1000)),
  };
}

const cookie = async () => (await cookies()).get(staff().cookieName)?.value;

/** Who is signed in; null for nobody. */
export async function signedIn(): Promise<SessionInfo | null> {
  const session = await staff().read(await cookie());
  return session && known(session);
}

/** Whether the person may do what `right` names, as the identity service answers each data route. */
async function may(right: Right, headers: Headers): Promise<boolean> {
  const [resource, action] = right.split("/");
  const answer = await fetch(`${settings().identity}/identity/v1/policy/decisions`, {
    method: "POST",
    headers,
    body: JSON.stringify({ resource, action, trace_id: randomUUID() }),
    signal: AbortSignal.timeout(RIGHTS_WITHIN_MS),
  });
  // Someone the identity service does not know may do nothing with data.
  if (answer.status === 401 || answer.status === 403) return false;
  if (!answer.ok) throw new Error(`the identity service answered ${answer.status} about ${right}`);
  return ((await answer.json()) as { decision: string }).decision === "allow";
}

/** Who opens a page, and what they may do with data: its menus come with it. Unanswered, `rights` is undefined. */
export async function arrived(): Promise<{ first: SessionInfo | null; rights?: Right[] }> {
  const opened = await staff().open(await cookie());
  if (opened.state === "signed-out") return { first: null };
  // One with no role, or whom the issuer cannot say, is signed in still: each screen says why it does not open.
  if (opened.state !== "open") return { first: await signedIn() };
  const first = known(opened.session);
  const headers = asStaff({ headers: await requestHeaders() }, opened.session.accessToken);
  headers.set("content-type", "application/json");
  try {
    const answers = await Promise.all(RIGHTS.map((right) => may(right, headers)));
    return { first, rights: RIGHTS.filter((_, at) => answers[at]) };
  } catch (error) {
    console.error("[menus] what a person may do was not answered:", error);
    return { first };
  }
}
