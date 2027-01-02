import { settings } from "./settings";
import { staff } from "./staff";

const SWEPT_EVERY_MS = 10 * 60 * 1000;

/** Next keeps serving after a failed register(): a server without its settings or its tables stops here instead, saying
 * which. */
export async function start(): Promise<void> {
  try {
    settings();
    await staff().sweep();
  } catch (error) {
    console.error("The console cannot start:", error);
    process.exit(1);
  }
  setInterval(() => {
    staff()
      .sweep()
      .catch((error: unknown) => console.warn("[session] what has ended was not deleted:", error));
  }, SWEPT_EVERY_MS).unref();
}
