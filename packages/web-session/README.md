# @perfectory/web-session

Signs people in and out of a web through Zitadel, and keeps their tokens on the web's server. The browser holds a random
value; the web's own database holds its hash, the tokens and who it is (`session.sql`, applied before each deployment).

A web makes one with its settings and calls what it needs:

```ts
export const members = webSession({ origin, callbackPath, issuer, clientId, scope, sameSite, lifetimeSeconds, db });

const opened = await members.open(cookie); // before every call to a service: open, signed-out, no-role or unavailable
```

- `read` answers from the table alone, for a page that only shows who is signed in. What calls a service uses `open`.
- `session.accessToken` and `session.claims` stay on the server.
- `browsers(cookie, person)` tells the person where they are signed in, and `endOne(person, id)` ends one of those.
- `endAll(person)` ends every browser's session of one person. A turned-off account needs it: turned on again, Zitadel
  takes its old refresh tokens.

`@perfectory/web-session/again` is apart from that and runs in a browser too: it asks once more, by the same
`Idempotency-Key`, what got no whole answer because the network changed or the server it went to had started anew.

`@perfectory/web-session/request-id` picks the number a request goes by in the web's log and in the services': the one the
edge in front of the web gave it, never the visitor's own.

`pnpm test` needs a PostgreSQL in `DATABASE_URL`, whose two tables it empties:

```bash
docker run -d --name web-session-test -e POSTGRES_PASSWORD=test -p 127.0.0.1:55439:5432 postgres:17-alpine
DATABASE_URL=postgres://postgres:test@127.0.0.1:55439/postgres pnpm test
```
