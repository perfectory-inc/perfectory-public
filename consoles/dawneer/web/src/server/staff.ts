import { rolesOf, webSession } from "@perfectory/web-session";
import { once } from "es-toolkit";
import { cookies } from "next/headers";
import { Pool } from "pg";
import type { SessionInfo } from "../api/client";
import doors from "../api/staff-doors.json";
import { settings } from "./settings";

const TWELVE_HOURS = 12 * 60 * 60;

/** When the person last set their password. Whoever is not known as staff has just changed theirs, as far as a session
 * goes; a session of who holds no role opens nothing, and is held to it again once they are given one. */
async function passwordChangedAt(token: string, signal: AbortSignal): Promise<Date | null> {
  const answer = await fetch(`${settings().foundation}/identity/v1/staff/password`, {
    headers: { authorization: `Bearer ${token}` },
    signal,
  });
  if (answer.status === 401 || answer.status === 404) return new Date();
  if (answer.status === 403) return null;
  if (!answer.ok) throw new Error(`the staff service answered ${answer.status} about a password`);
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

/** What a person with these roles can do: the routes of staff whose doors let them in. */
export function opened(roles: readonly string[]): string[] {
  return Object.entries<string[]>(doors)
    .filter(([, open]) => open.length === 0 || open.some((role) => roles.includes(role)))
    .map(([name]) => name);
}

/** Who is signed in, as the screens may know it; null for nobody. */
export async function signedIn(): Promise<SessionInfo | null> {
  const session = await staff().read((await cookies()).get(staff().cookieName)?.value);
  if (!session) return null;
  const given = session.claims["urn:zitadel:iam:user:metadata"] as { staff_name?: string } | undefined;
  const roles = rolesOf(session.claims);
  return {
    sub: session.person,
    name: Buffer.from(given?.staff_name ?? "", "base64url").toString(),
    email: session.email ?? "",
    roles,
    can: opened(roles),
    csrf: session.csrf,
    gongzzang: settings().gongzzang,
    photos: settings().photoOrigin,
    ends_in_seconds: Math.max(0, Math.floor((session.endsAt.getTime() - Date.now()) / 1000)),
  };
}
