import { getDb } from "./db";
import { members } from "./members";

const EVERY_MS = 10 * 60 * 1000;

/** Deletes the expired rows of the web's tables; every reader already takes one as absent. */
export async function sweepExpired(): Promise<void> {
  await members.sweep();
  await getDb().query("DELETE FROM rate_limit_window WHERE expires_at <= now()");
}

/** For as long as the server runs; a pass that fails is logged and the next one tries again. */
export function keepSwept(): void {
  setInterval(() => {
    sweepExpired().catch((error: unknown) => {
      console.warn("[session] expired rows were not swept:", error);
    });
  }, EVERY_MS).unref();
}
