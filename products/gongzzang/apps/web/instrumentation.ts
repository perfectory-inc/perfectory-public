export async function register() {
  // Next logs a failed register() as "Failed to prepare server" and keeps serving: a server without its settings
  // exits here instead, naming them.
  if (process.env.NEXT_RUNTIME === "nodejs") {
    await import("./lib/env").catch((error: unknown) => {
      console.error(error);
      process.exit(1);
    });
    (await import("./lib/session/sweep")).keepSwept();
  }
}
