import { Pool } from "pg";
import { env } from "@/lib/env";

let pool: Pool | null = null;

/**
 * The gongzzang database the sessions, denied tokens, refresh locks and rate windows live in (gongzzang-api's
 * migration `..._sessions_tokens_locks_and_rate_windows_live_in_postgres`). Expired rows read as absent here;
 * gongzzang-api's sweep deletes them.
 */
export function getDb(): Pool {
  if (pool === null) {
    // Its share of the database's budget (env DB_POOL_MAX). Every use is one pool.query: a connection is held for one
    // statement and returned, never across an await, so a small pool queues statements, not requests.
    // Without a limit a request waits for a connection for ever (pg's default).
    pool = new Pool({
      connectionString: env.DATABASE_URL,
      max: env.DB_POOL_MAX,
      connectionTimeoutMillis: 3_000,
    });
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
