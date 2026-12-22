import { randomBytes } from "node:crypto";
import type { BrowserContext } from "@playwright/test";
import { Client } from "pg";

const SID_COOKIE_NAME = "sid";
const SESSION_TTL_SEC = 60 * 60;

interface E2eSessionOptions {
  roles?: string[];
  baseURL?: string;
}

export async function plantAuthenticatedSession(
  context: BrowserContext,
  options: E2eSessionOptions = {},
): Promise<string> {
  const sid = randomBytes(32).toString("hex");
  const session = {
    sub: "playwright",
    jti: `jti-${sid}`,
    roles: options.roles ?? [],
    access_token: "playwright-access-token",
    refresh_token: "playwright-refresh-token",
    id_token: "playwright-id-token",
    exp: Math.floor(Date.now() / 1000) + SESSION_TTL_SEC,
    // The app's issuer, as playwright.config.ts gives it: a session of another issuer is refreshed.
    issuer: process.env.ZITADEL_ISSUER ?? "http://localhost:8443",
  };

  // The session row the app reads (lib/session/store.ts), in the database the app is given.
  const db = new Client({
    connectionString:
      process.env.DATABASE_URL ??
      "postgres://gongzzang:changeme_local_only@localhost:15432/gongzzang",
  });
  await db.connect();
  try {
    await db.query(
      "INSERT INTO web_session (sid, data, expires_at) VALUES ($1, $2, now() + make_interval(secs => $3))",
      [sid, session, SESSION_TTL_SEC],
    );
  } finally {
    await db.end();
  }

  await context.addCookies([
    {
      name: SID_COOKIE_NAME,
      value: sid,
      url: options.baseURL ?? "http://127.0.0.1:3100",
      httpOnly: true,
      sameSite: "Strict",
    },
  ]);

  return sid;
}
