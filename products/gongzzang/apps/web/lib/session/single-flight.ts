import { randomBytes } from "node:crypto";
import { getDb } from "./db";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** 잠금을 잡는다: 없거나 만료된 잠금만 내 token 으로 바뀐다. 잡으면 token, 못 잡으면 null. */
export async function acquireLock(key: string, ttlSec: number): Promise<string | null> {
  const token = randomBytes(16).toString("hex");
  const { rowCount } = await getDb().query(
    `INSERT INTO single_flight_lock (key, token, expires_at) VALUES ($1, $2, now() + make_interval(secs => $3))
     ON CONFLICT (key) DO UPDATE SET token = EXCLUDED.token, expires_at = EXCLUDED.expires_at
     WHERE single_flight_lock.expires_at <= now()`,
    [key, token, ttlSec],
  );
  return rowCount === 1 ? token : null;
}

// CAS 삭제 — 다른 holder 의 lock 은 지우지 않음
export async function releaseLock(key: string, token: string): Promise<void> {
  await getDb().query("DELETE FROM single_flight_lock WHERE key = $1 AND token = $2", [key, token]);
}

export interface WithLockOptions<T> {
  onLocked?: () => Promise<T>;
  maxRetries?: number; // default 3
  retryDelayMs?: number; // default 100
}

export async function withLock<T>(
  key: string,
  ttlSec: number,
  run: () => Promise<T>,
  options: WithLockOptions<T> = {},
): Promise<T> {
  const maxRetries = options.maxRetries ?? 3;
  const retryDelayMs = options.retryDelayMs ?? 100;

  for (let i = 0; i <= maxRetries; i++) {
    const tok = await acquireLock(key, ttlSec);
    if (tok) {
      try {
        return await run();
      } finally {
        releaseLock(key, tok).catch((err: Error) => {
          // lock 은 만료 시각으로 풀림 — log 만 남기고 run() 의 에러 우선
          console.error(`[single-flight] releaseLock failed for key='${key}':`, err);
        });
      }
    }
    if (i < maxRetries) await sleep(retryDelayMs);
  }
  if (options.onLocked) return options.onLocked();
  throw new Error(`failed to acquire lock '${key}' after ${maxRetries} retries`);
}
