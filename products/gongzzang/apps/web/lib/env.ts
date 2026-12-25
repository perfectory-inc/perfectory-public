import { z } from "zod";
import platformHosts from "./platform-hosts.json";

/**
 * Shared client/server schema. Only NEXT_PUBLIC_* values are inlined into the
 * browser bundle.
 */
const optionalUrl = z.preprocess(
  (value) => (typeof value === "string" && value.trim() === "" ? undefined : value),
  z.string().url().optional(),
);

const forbiddenPublicClientIds = new Set(["naver-maps-placeholder", "your_naver_client_id_here"]);
const devInternalAuthSecret = "dev-internal-auth-must-be-shared";
const forbiddenProductionSessionSecrets = new Set([
  "change-me-to-random-32-byte-base64-string-aaaaaaaaaa",
  "ci-placeholder-secret-32-bytes-padding-ok",
  "test-secret-placeholder-32-chars-x",
]);
const forbiddenProductionZitadelIdentifiers = new Set([
  "ci-placeholder",
  "demo-client",
  "placeholder",
  "test-client",
  "x",
  "your_zitadel_client_id_here",
]);
const isProduction = process.env.NODE_ENV === "production";
const loopbackHostnames = new Set(["127.0.0.1", "::1", "[::1]", "localhost"]);

const isNotRepeatedProductionSecret = (value: string) => {
  if (!isProduction) {
    return true;
  }
  return new Set(value).size > 1;
};

const isProductionPublicUrl = (value: string) => {
  if (!isProduction) {
    return true;
  }
  const parsedUrl = new URL(value);
  return (
    parsedUrl.protocol === "https:" && !loopbackHostnames.has(parsedUrl.hostname.toLowerCase())
  );
};

const productionPublicUrlMessage = "must use a public https URL in production";
const productionDatabaseUrlMessage =
  "must be a non-loopback postgres URL with an sslmode in production";

const requiredUrl = z.string().url();

// A base address a reader puts its path on: held without its closing slash, so no reader cuts one.
const asBase = (url: string) => url.replace(/\/+$/, "");

const poolSize = z.coerce.number().int().positive();

const requiredProductionPublicUrl = requiredUrl.refine(isProductionPublicUrl, {
  message: productionPublicUrlMessage,
});

const requiredProductionDatabaseUrl = requiredUrl.refine(
  (value) => {
    if (!isProduction) {
      return true;
    }
    const parsedUrl = new URL(value);
    return (
      (parsedUrl.protocol === "postgres:" || parsedUrl.protocol === "postgresql:") &&
      !loopbackHostnames.has(parsedUrl.hostname.toLowerCase()) &&
      parsedUrl.searchParams.has("sslmode")
    );
  },
  {
    message: productionDatabaseUrlMessage,
  },
);

const optionalProductionPublicUrl = z.preprocess(
  (value) => (typeof value === "string" && value.trim() === "" ? undefined : value),
  requiredProductionPublicUrl.optional(),
);

const requiredPublicClientId = z
  .string()
  .trim()
  .min(1)
  .refine((value) => !forbiddenPublicClientIds.has(value), {
    message: "must be configured explicitly",
  });

const requiredInternalAuthSecret = z
  .string()
  .trim()
  .min(16)
  .refine((value) => !isProduction || value.length >= 32, {
    message: "must be at least 32 characters in production",
  })
  .refine((value) => !isProduction || value !== devInternalAuthSecret, {
    message: "must be configured explicitly in production",
  })
  .refine(isNotRepeatedProductionSecret, {
    message: "must not be a repeated character in production",
  });

const requiredSessionSecret = z
  .string()
  .trim()
  .min(32)
  .refine((value) => !isProduction || !forbiddenProductionSessionSecrets.has(value), {
    message: "must be configured explicitly in production",
  })
  .refine(isNotRepeatedProductionSecret, {
    message: "must not be a repeated character in production",
  });

const requiredZitadelIdentifier = z
  .string()
  .trim()
  .min(1)
  .refine((value) => !isProduction || !forbiddenProductionZitadelIdentifiers.has(value), {
    message: "must be configured explicitly in production",
  });

// The Gongzzang API, which only the server calls (the browser goes through /api/proxy): in the same task, so a
// loopback http URL is right in production too.
const gongzzangApiUrl = isProduction ? requiredUrl : requiredUrl.default("http://localhost:8080");
// The runtime manifest the map reads; absent, the tile gateway's (lib/map/vector-tile-manifest.ts).
const tilesManifestUrl = isProduction ? optionalProductionPublicUrl : optionalUrl;
// The R2 edge that serves pre-baked parcel-by-PNU JSON. Parcel detail reads
// this directly, no server hop: the browser fetches the baked object through the thin
// Cloudflare Worker. Defaults to the platform serving host in development.
// Symmetric with NEXT_PUBLIC_BUILDING_EDGE_BASE_URL: a real serving default that is still a
// public https URL in production, overridable per environment.
// The serving hosts are the gateways' `public_hostname`s of the foundation connection contract, generated into
// ./platform-hosts.json (scripts/catalog/declared_definitions.py, SSOT item 7): no host is written here. Every
// gateway answers on the one front door host, each under its own path, so a reader adds its path.
const platformServingUrl = (gateway: keyof typeof platformHosts.public) =>
  requiredProductionPublicUrl.default(`https://${platformHosts.public[gateway]}`).transform(asBase);
const parcelEdgeBaseUrl = platformServingUrl("parcel_by_pnu_gateway");

const PublicEnvSchema = z.object({
  NEXT_PUBLIC_TILES_MANIFEST_URL: tilesManifestUrl,
  NEXT_PUBLIC_PARCEL_EDGE_BASE_URL: parcelEdgeBaseUrl,
  NEXT_PUBLIC_BUILDING_EDGE_BASE_URL: platformServingUrl("building_by_pnu_gateway"),
  // The industrial-complex index and profiles.
  NEXT_PUBLIC_PROFILE_EDGE_BASE_URL: platformServingUrl("profile_gateway"),
  // The unit price lane's gateway.
  NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL: platformServingUrl("by_pnu_lanes.unit-price"),
  // The edit store's public overlay of admin polygon edits not yet baked into the tiles.
  NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL: platformServingUrl("map_edit_gateway"),
  // The API platform's edge Worker: the listings.
  NEXT_PUBLIC_PLATFORM_API_BASE_URL: platformServingUrl("api_edge"),
});

const serviceUrl = requiredUrl
  .default(`https://${platformHosts.public.api_edge}`)
  .transform(asBase);

/**
 * Server-only schema. These values must never be read from browser code.
 */
const ServerEnvSchema = PublicEnvSchema.extend({
  GONGZZANG_API_URL: gongzzangApiUrl,
  // The platform's services as the server asks them: in AWS their names inside the VPC, over http.
  FOUNDATION_PLATFORM_LISTING_API_URL: serviceUrl,
  FOUNDATION_PLATFORM_MEMBER_API_URL: serviceUrl,
  // This web's bearer on the member API's sign-in routes (infra/aws member-api.tf member_sign_in_caller). Outside
  // production it may be absent, and nobody signs in on our own page then.
  FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER: isProduction
    ? z.string().trim().min(1)
    : z.string().optional(),
  // Public (every page's map script carries it), but read at run time so one image serves every environment; the
  // root layout renders per request.
  NAVER_MAPS_CLIENT_ID: requiredPublicClientId,
  ZITADEL_ISSUER: isProduction ? requiredProductionPublicUrl : requiredUrl,
  ZITADEL_CLIENT_ID: requiredZitadelIdentifier,
  ZITADEL_AUDIENCE: requiredZitadelIdentifier,
  // The members' organization (identity results member_org_id): sign-in and registration use its policy and providers.
  // A local Zitadel has none, so outside production it may be absent and the instance's default applies.
  ZITADEL_ORGANIZATION_ID: isProduction
    ? requiredZitadelIdentifier
    : requiredZitadelIdentifier.optional(),
  ZITADEL_REDIRECT_URI: isProduction ? requiredProductionPublicUrl : requiredUrl,
  // The gongzzang database: sessions, denied tokens, refresh locks and rate windows (lib/session/db.ts).
  DATABASE_URL: isProduction ? requiredProductionDatabaseUrl : requiredUrl,
  // The most connections the web holds of it: its task's, set from the platform's database budget
  // (database.connection_budget gongzzang_web, infra/aws gongzzang.tf). Required in production; a local run takes 2.
  DB_POOL_MAX: isProduction ? poolSize : poolSize.default(2),
  SESSION_SECRET: requiredSessionSecret,
  // services/gongzzang-api /internal/auth/event shared secret. A mismatch yields 401
  // responses and missing audit events. Production must source this from
  // infrastructure secrets; local development uses the explicit dev default.
  INTERNAL_AUTH_SECRET: isProduction
    ? requiredInternalAuthSecret
    : requiredInternalAuthSecret.default(devInternalAuthSecret),
  // Where customers' mail is received (the platform contract's member_api.inquiry.address), absent until it is: the
  // pages show no way to ask before that (components/members/inquiry.tsx).
  INQUIRY_ADDRESS: z.preprocess((value) => value || undefined, z.email().optional()),
  // Our load test's token (the platform's gongzzang_app.load_token_source): a request carrying it skips the rate
  // limits (lib/ratelimit.ts). Absent, nothing is skipped.
  GONGZZANG_LOAD_TOKEN: z.string().min(1).optional(),
});

const isServer = typeof window === "undefined";
const Schema = isServer ? ServerEnvSchema : PublicEnvSchema;

const parsed = Schema.safeParse({
  NEXT_PUBLIC_TILES_MANIFEST_URL: process.env.NEXT_PUBLIC_TILES_MANIFEST_URL,
  NEXT_PUBLIC_PARCEL_EDGE_BASE_URL: process.env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL,
  NEXT_PUBLIC_BUILDING_EDGE_BASE_URL: process.env.NEXT_PUBLIC_BUILDING_EDGE_BASE_URL,
  NEXT_PUBLIC_PROFILE_EDGE_BASE_URL: process.env.NEXT_PUBLIC_PROFILE_EDGE_BASE_URL,
  NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL: process.env.NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL,
  NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL: process.env.NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL,
  NEXT_PUBLIC_PLATFORM_API_BASE_URL: process.env.NEXT_PUBLIC_PLATFORM_API_BASE_URL,
  GONGZZANG_API_URL: process.env.GONGZZANG_API_URL,
  FOUNDATION_PLATFORM_LISTING_API_URL: process.env.FOUNDATION_PLATFORM_LISTING_API_URL,
  FOUNDATION_PLATFORM_MEMBER_API_URL: process.env.FOUNDATION_PLATFORM_MEMBER_API_URL,
  FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER: process.env.FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER,
  NAVER_MAPS_CLIENT_ID: process.env.NAVER_MAPS_CLIENT_ID,
  INQUIRY_ADDRESS: process.env.INQUIRY_ADDRESS,
  ZITADEL_ISSUER: process.env.ZITADEL_ISSUER,
  ZITADEL_CLIENT_ID: process.env.ZITADEL_CLIENT_ID,
  ZITADEL_AUDIENCE: process.env.ZITADEL_AUDIENCE,
  ZITADEL_ORGANIZATION_ID: process.env.ZITADEL_ORGANIZATION_ID,
  ZITADEL_REDIRECT_URI: process.env.ZITADEL_REDIRECT_URI,
  DATABASE_URL: process.env.DATABASE_URL,
  DB_POOL_MAX: process.env.DB_POOL_MAX,
  SESSION_SECRET: process.env.SESSION_SECRET,
  INTERNAL_AUTH_SECRET: process.env.INTERNAL_AUTH_SECRET,
  GONGZZANG_LOAD_TOKEN: process.env.GONGZZANG_LOAD_TOKEN,
});

if (!parsed.success) {
  throw new Error(
    `Invalid environment variables: ${JSON.stringify(parsed.error.flatten().fieldErrors)}`,
  );
}

/**
 * Server-only env export. Use secrets only from Route Handlers or Server
 * Components.
 */
export const env = parsed.data as z.infer<typeof ServerEnvSchema>;
export type Env = z.infer<typeof ServerEnvSchema>;
