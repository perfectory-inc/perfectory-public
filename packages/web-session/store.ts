import { createHash } from "node:crypto";
import type { JWTPayload } from "jose";

/** What this package asks of `pg`: each statement by itself, so no connection is held while the issuer is asked. */
export interface Database {
  query(
    text: string,
    values?: unknown[],
  ): Promise<{ rows: Record<string, unknown>[]; rowCount: number | null }>;
}

export interface Tokens {
  readonly accessToken: string;
  /** When the access token stops working (epoch seconds). */
  readonly accessEnds: number;
  /** What the access token says, its signature checked when it came. */
  readonly claims: JWTPayload;
  readonly refreshToken: string | null;
  /** Kept only to end the issuer's session. */
  readonly idToken: string | null;
}

export interface Held extends Tokens {
  /** When the person gave their credentials (epoch seconds), which may be well before this web signed them in. */
  readonly authTime: number;
  readonly email: string | null;
  readonly csrf: string;
}

export interface Row {
  readonly id: string;
  readonly person: string;
  readonly signedInAt: Date;
  readonly endsAt: Date;
  readonly held: Held;
}

/** One browser a person is signed in with. */
export interface SignedInBrowser {
  readonly id: string;
  /** Its `User-Agent` at the sign-in, null when it sent none. */
  readonly browser: string | null;
  readonly signedInAt: Date;
  /** To within the life of an access token, whose renewal says it. */
  readonly usedAt: Date;
}

export interface Pending {
  readonly verifier: string;
  readonly nonce: string;
  readonly returnTo: string;
  /** Whether the issuer was told to ask for the credentials again. */
  readonly asked: boolean;
}

/** How long one request may take to renew a session's tokens before another tries: longer than its calls' time limits. */
const RENEWING_SECONDS = 30;
const PENDING_SECONDS = 600;
/** Longer than any browser's own name for itself. */
const BROWSER_CHARACTERS = 400;

const COLUMNS = `id, person, signed_in_at AS "signedInAt", expires_at AS "endsAt", held`;

export const hashOf = (value: string): string => createHash("sha256").update(value).digest("hex");

export class Store {
  constructor(private readonly db: Database) {}

  async begin(state: string, browser: string, pending: Pending): Promise<void> {
    await this.db.query(
      `INSERT INTO pending_sign_in (id, browser, held, expires_at)
       VALUES ($1, $2, $3, now() + make_interval(secs => $4))`,
      [hashOf(state), hashOf(browser), pending, PENDING_SECONDS],
    );
  }

  /** The sign-in of `state`, once: a refused or a replayed callback leaves nothing to try again. */
  async finish(state: string): Promise<{ browser: string; held: Pending } | null> {
    const { rows } = await this.db.query(
      "DELETE FROM pending_sign_in WHERE id = $1 RETURNING browser, held, expires_at > now() AS live",
      [hashOf(state)],
    );
    return rows[0]?.live ? (rows[0] as unknown as { browser: string; held: Pending }) : null;
  }

  /** Where the sign-in this browser has under way goes back to. */
  async returnTo(browser: string): Promise<string | undefined> {
    const { rows } = await this.db.query(
      `SELECT held->>'returnTo' AS "returnTo" FROM pending_sign_in WHERE browser = $1 AND expires_at > now()`,
      [hashOf(browser)],
    );
    return rows[0]?.returnTo as string | undefined;
  }

  async insert(
    cookie: string,
    person: string,
    held: Held,
    seconds: number,
    browser: string | null,
  ): Promise<Row> {
    const { rows } = await this.db.query(
      `INSERT INTO open_session (id, person, held, expires_at, browser)
       VALUES ($1, $2, $3, now() + make_interval(secs => $4), left($5, ${BROWSER_CHARACTERS})) RETURNING ${COLUMNS}`,
      [hashOf(cookie), person, held, seconds, browser],
    );
    return rows[0] as unknown as Row;
  }

  async get(id: string): Promise<Row | null> {
    const { rows } = await this.db.query(
      `SELECT ${COLUMNS} FROM open_session WHERE id = $1 AND expires_at > now()`,
      [id],
    );
    return (rows[0] as unknown as Row) ?? null;
  }

  /** The session, for the one request that may renew it now; null while another does, or when it is gone. */
  async claim(id: string): Promise<Row | null> {
    const { rows } = await this.db.query(
      `UPDATE open_session SET renewing_until = now() + make_interval(secs => $2)
       WHERE id = $1 AND expires_at > now() AND renewing_until <= now() RETURNING ${COLUMNS}`,
      [id, RENEWING_SECONDS],
    );
    return (rows[0] as unknown as Row) ?? null;
  }

  async release(id: string): Promise<void> {
    await this.db.query("UPDATE open_session SET renewing_until = '-infinity' WHERE id = $1", [id]);
  }

  /**
   * Puts renewed tokens in the place of `current`'s, only while the session still holds those: one that was ended in the
   * meantime does not come back.
   */
  async renew(current: Row, tokens: Tokens): Promise<Row | null> {
    const { rows } = await this.db.query(
      `UPDATE open_session SET held = held || $3::jsonb, renewing_until = '-infinity', used_at = now()
       WHERE id = $1 AND expires_at > now() AND held->>'accessToken' = $2 RETURNING ${COLUMNS}`,
      [current.id, current.held.accessToken, tokens],
    );
    return (rows[0] as unknown as Row) ?? null;
  }

  /** The browsers `person` is signed in with, the last used first. */
  async of(person: string): Promise<SignedInBrowser[]> {
    const { rows } = await this.db.query(
      `SELECT id, browser, signed_in_at AS "signedInAt", used_at AS "usedAt"
         FROM open_session WHERE person = $1 AND expires_at > now() ORDER BY used_at DESC, id`,
      [person],
    );
    return rows as unknown as SignedInBrowser[];
  }

  /**
   * Reads and ends a session in one statement, so what it answers is the last it ever held; with `person`, one of theirs
   * alone.
   */
  async take(id: string, person: string | null = null): Promise<Row | null> {
    const { rows } = await this.db.query(
      `DELETE FROM open_session WHERE id = $1 AND person = coalesce($2, person)
       RETURNING ${COLUMNS}, expires_at > now() AS live`,
      [id, person],
    );
    return rows[0]?.live ? (rows[0] as unknown as Row) : null;
  }

  async takeAll(person: string): Promise<Row[]> {
    const { rows } = await this.db.query(
      `DELETE FROM open_session WHERE person = $1 RETURNING ${COLUMNS}, expires_at > now() AS live`,
      [person],
    );
    return rows.filter(({ live }) => live) as unknown as Row[];
  }

  async sweep(): Promise<void> {
    for (const table of ["open_session", "pending_sign_in"])
      await this.db.query(`DELETE FROM ${table} WHERE expires_at <= now()`);
  }
}
