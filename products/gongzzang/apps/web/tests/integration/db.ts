import { getDb } from "@/lib/session/db";

/** Empties the session tables (the integration lane runs one file at a time against one database). */
export async function emptySessionTables(): Promise<void> {
  await getDb().query("TRUNCATE open_session, pending_sign_in, rate_limit_window");
}
