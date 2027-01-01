import { members } from "./members";

const EVERY_MS = 10 * 60 * 1000;

/**
 * Deletes the expired sessions for as long as the server runs; every reader already takes one as absent. A pass that
 * fails is logged and the next one tries again.
 */
export function keepSwept(): void {
  setInterval(() => {
    members.sweep().catch((error: unknown) => {
      console.warn("[session] expired rows were not swept:", error);
    });
  }, EVERY_MS).unref();
}
