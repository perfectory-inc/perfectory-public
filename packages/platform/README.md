# @perfectory/platform

The platform services as a web calls them: types, one function an operation and its TanStack Query options, made from
the services' OpenAPI documents. `generated/` is not committed; every script here, and those of a web that uses this
package, write it first.

| Import | What it is |
|---|---|
| `@perfectory/platform/member`, `…/listing`, … | that service's functions and types (`myStanding()`) |
| `@perfectory/platform/member/query`, … | the same for TanStack Query (`myStandingOptions()`, `takeInterestMutation()`) |
| `@perfectory/platform/documents` | the types of the published documents a web reads by their schema alone |
| `@perfectory/platform` | `PlatformError` (every refusal is thrown as one), `clientFor` (a server's client) |
| `@perfectory/platform/relay`, `…/relay-staff` | what a web's relay passes on: the operations a member's or a staff member's token, or anyone, may call |

In a browser a call goes to the web's own `/api/platform`, which puts the token of who is signed in on it. On a server a call names
its client, made for that one request.

Another service: its name in `SERVICES` (`generate.mjs`) and its two entries in `package.json` `exports`.
