import { Pool } from "pg";
import { env } from "@/lib/env";

/** The most connections the web holds of the gongzzang database (its share of the database's budget). */
export const DB_POOL_MAX = 5;

let pool: Pool | null = null;

/**
 * The gongzzang database the sessions, denied tokens, refresh locks and rate windows live in (gongzzang-api's
 * migration `..._sessions_tokens_locks_and_rate_windows_live_in_postgres`). Expired rows read as absent here;
 * gongzzang-api's sweep deletes them.
 */
export function getDb(): Pool {
  if (pool === null) {
    pool = new Pool({ connectionString: env.DATABASE_URL, max: DB_POOL_MAX });
    // An idle client's failure would otherwise crash the process; the next query reconnects.
    pool.on("error", (err: Error) => {
      console.error(`[db] idle connection error: ${err.message}`);
    });
  }
  return pool;
}

// 테스트용 — pool 강제 reset
export async function __resetDbForTest(): Promise<void> {
  if (pool) {
    const ending = pool;
    pool = null;
    await ending.end();
  }
}
