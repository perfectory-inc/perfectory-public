---
name: add-migration
description: Use when adding a database migration (SQL schema change) in any perfectory area — 14-digit naming rule, sqlx migrate add usage and its sequential-inference trap, per-area migrations/ directories, enforcing guards, and the local-DB recreate caveat.
---

# Add a database migration

## Rule

`YYYYMMDDHHMMSS_<snake_case>.sql` — 14-digit UTC timestamp version + snake_case
intent slug (change intent like `add_listing_index`, not a table name).
Forward-only: a merged migration file is immutable; fix mistakes with a new
`revert_x` / `fix_<cause>` migration.

## Where

Each area owns one `migrations/` directory:

- `platforms/foundation-platform/migrations/`
- `platforms/identity-platform/migrations/`

Gongzzang has none: its web's own tables are two files, applied whole before each deployment
(`packages/web-session/session.sql`, `products/gongzzang/apps/web/db/limits.sql`).

## Command

From the area root (sqlx-cli 0.8.6):

```bash
sqlx migrate add --timestamp <snake_case_intent>
```

Why `--timestamp` explicitly: sqlx infers SEQUENTIAL versioning when the last
two existing versions differ by exactly 1, and would emit `last+1` instead of
the current UTC timestamp. Both forms apply,
but `+1` versions collide when two branches add migrations in parallel;
`--timestamp` avoids that.

## What enforces this

- `scripts/ci/ci_wait.py --land` refuses a change to a migration main already has and a version used twice.
- CI's `repo` job runs squawk over new migrations and applies every area's to an empty database.
- CI's `foundation-db-before` runs the database tests of the release production runs on this branch's migrations and grants.
  What that release still reads leaves in the deploy after the one that stops reading it. A new column every row must have
  gets `CHECK (<column> IS NOT NULL) NOT VALID`: without it, that release leaves the column empty and no test says so.

## Local DB recreate caveat

Renaming existing migration files (permitted once pre-launch)
invalidates previously-applied local sqlx histories (`_sqlx_migrations` stores
the version). After any rename — or a partially-failed migration — recreate the
local DB:

```bash
sqlx database drop -y && sqlx database create && sqlx migrate run --source migrations
```

Never hand-edit `_sqlx_migrations` outside local dev.
