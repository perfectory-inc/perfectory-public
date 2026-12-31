import { once } from "es-toolkit";
import { z } from "zod";

const origin = z.url().transform((url) => new URL(url).origin);
const base = z.url().transform((url) => url.replace(/\/+$/, ""));
const zitadelId = z.string().regex(/^\d+$/, "a Zitadel id is digits");

const Settings = z.object({
  /** The origin staff open in the browser. */
  DAWNEER_PUBLIC_BASE_URL: origin,
  DAWNEER_ZITADEL_ISSUER_URL: base,
  /** Zitadel by its private name, for the question every relayed request asks: its public way in counts requests by address. */
  DAWNEER_ZITADEL_INTERNAL_URL: base.optional(),
  /** Tokens carry it as their audience, or no service takes them. */
  DAWNEER_ZITADEL_PROJECT_ID: zitadelId,
  /** The staff's organization: the login looks a user up there alone. */
  DAWNEER_ZITADEL_ORG_ID: zitadelId,
  OIDC_CLIENT_ID: z.string().min(1),
  OIDC_CLIENT_SECRET: z.string().min(1),
  DAWNEER_FOUNDATION_API_BASE_URL: base,
  DAWNEER_IDENTITY_API_BASE_URL: base,
  /** The API edge, which passes the staff token on to the listing and the member service. */
  DAWNEER_LISTING_API_BASE_URL: base,
  /** Where a member's document photo is shown from: a signed address of the member service's bucket. */
  DAWNEER_DOCUMENT_PHOTO_ORIGIN: origin,
  /** The member site, where a listing's own page is. */
  DAWNEER_GONGZZANG_BASE_URL: origin,
  DAWNEER_DATABASE_URL: z.url({ protocol: /^postgres(ql)?$/ }),
});

/** What the server is told by its environment, read once. */
export const settings = once(() => {
  const read = Settings.safeParse(process.env);
  // The names and what is wrong with them, never a value.
  if (!read.success) throw new Error(`The console's settings:\n${z.prettifyError(read.error)}`);
  const given = read.data;
  return {
    origin: given.DAWNEER_PUBLIC_BASE_URL,
    issuer: given.DAWNEER_ZITADEL_ISSUER_URL,
    issuerInternal: given.DAWNEER_ZITADEL_INTERNAL_URL,
    project: given.DAWNEER_ZITADEL_PROJECT_ID,
    organization: given.DAWNEER_ZITADEL_ORG_ID,
    clientId: given.OIDC_CLIENT_ID,
    clientSecret: given.OIDC_CLIENT_SECRET,
    foundation: given.DAWNEER_FOUNDATION_API_BASE_URL,
    identity: given.DAWNEER_IDENTITY_API_BASE_URL,
    edge: given.DAWNEER_LISTING_API_BASE_URL,
    // The browser asks the edge itself for a listing's photo.
    photoOrigin: new URL(given.DAWNEER_LISTING_API_BASE_URL).origin,
    documentOrigin: given.DAWNEER_DOCUMENT_PHOTO_ORIGIN,
    gongzzang: given.DAWNEER_GONGZZANG_BASE_URL,
    database: given.DAWNEER_DATABASE_URL,
  };
});
