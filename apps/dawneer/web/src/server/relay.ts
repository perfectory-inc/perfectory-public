import { settings } from "./settings";
import relayed from "../api/relayed-routes.json";

/** What stands for an id in a route of `relayed-routes.json`. */
const IDS: Record<string, string> = {
  uuid: "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
  // A person's id at the issuer.
  account: "[0-9]{1,40}",
  // An AWS lane's, as orchestration/jobs.v1.json names it.
  lane: "[a-z][a-z0-9_]*",
  // The one Amazon SES gives a mail it receives.
  mail: "[A-Za-z0-9-]{1,128}",
  // A message's place in its conversation.
  number: "[0-9]{1,10}",
  // A terms version's, as the member contract's `terms_id` is written.
  terms: "[a-z0-9][a-z0-9-]{0,62}",
};

const ROUTES = relayed.routes.map(({ method, api, path }) => ({
  method,
  api,
  pattern: new RegExp(`^${path.replaceAll(".", "\\.").replace(/\{(\w+)\}/g, (_, id: string) => IDS[id] ?? "(?!)")}$`),
}));

/** The API whose answers are everyone's. */
export const OPEN = "documents";

/** Where each API is, by the name the screens call it. */
const bases = () => {
  const { foundation, identity, edge } = settings();
  return new Map([
    ["foundation", `${foundation}/catalog/v1`],
    ["data-catalog", `${foundation}/data-catalog/v1`],
    ["listing", `${edge}/v1`],
    ["member", `${edge}/v1`],
    // What everyone may read: published documents, asked for without the staff member's token.
    [OPEN, `${edge}/v1`],
    ["identity", `${identity}/identity/v1`],
  ]);
};

/**
 * The service's address of `method api/path`, or null for one no screen calls. The services decide who may do what; this
 * only narrows what a signed-in browser can ask for at all.
 */
export function addressOf(method: string, api: string, path: string): string | null {
  const listed = ROUTES.some((route) => route.method === method && route.api === api && route.pattern.test(path));
  const base = bases().get(api);
  return listed && base ? `${base}/${path}` : null;
}
