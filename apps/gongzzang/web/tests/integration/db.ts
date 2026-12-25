import { getDb } from "@/lib/session/db";

/** Empties the session tables (the integration lane runs one file at a time against one database). */
export async function emptySessionTables(): Promise<void> {
  await getDb().query("TRUNCATE web_session, denied_token, single_flight_lock, rate_limit_window");
}

/** Seconds until `sid`'s session row expires, or null without one. */
export async function sessionTtlSec(sid: string): Promise<number | null> {
  const { rows } = await getDb().query<{ ttl: number }>(
    "SELECT extract(epoch FROM expires_at - now())::float8 AS ttl FROM web_session WHERE sid = $1",
    [sid],
  );
  return rows[0]?.ttl ?? null;
}
