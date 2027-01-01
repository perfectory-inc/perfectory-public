// Who is signed in: the console's own server says it, and no platform service.
import { callWith } from "@perfectory/platform/browser";
import type { Operation } from "@perfectory/platform/relay-staff";

export interface SessionInfo {
  sub: string;
  name: string;
  email: string;
  /** What the person can do: the staff's operations whose doors let them in. */
  can: Operation[];
  csrf: string;
  /** The member site's origin, where a listing's own page is. */
  gongzzang: string;
  /** The public API's origin, where a listing's photos are shown from. */
  photos: string;
  /** How long the session still lives. */
  ends_in_seconds: number;
}

/** Puts the session's CSRF value on every call of this page's: the relay takes no write without it. */
export const callAs = (csrf: string): void => callWith({ "x-csrf": csrf });

/** Who is signed in, or null. */
export async function loadSession(): Promise<SessionInfo | null> {
  const response = await fetch("/api/session");
  if (response.status === 401) return null;
  if (!response.ok) throw new Error(`who is signed in was answered ${response.status}`);
  return (await response.json()) as SessionInfo;
}

/** Ends the session and returns where to send the browser. */
export async function signOut({ csrf }: SessionInfo): Promise<string> {
  const response = await fetch("/auth/logout", { method: "POST", headers: { "x-csrf": csrf } });
  const body = (await response.json().catch(() => ({}))) as { end_session_url?: string | null };
  return body.end_session_url ?? "/";
}
