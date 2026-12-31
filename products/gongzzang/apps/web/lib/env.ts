import { z } from "zod";
import { SHAPE } from "./fault-line";
import platformHosts from "./platform-hosts.json";
import { env as publicEnv } from "./public-env";

const forbiddenPublicClientIds = new Set(["naver-maps-placeholder", "your_naver_client_id_here"]);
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

const requiredPublicClientId = z
  .string()
  .trim()
  .min(1)
  .refine((value) => !forbiddenPublicClientIds.has(value), {
    message: "must be configured explicitly",
  });

const requiredZitadelIdentifier = z
  .string()
  .trim()
  .min(1)
  .refine((value) => !isProduction || !forbiddenProductionZitadelIdentifiers.has(value), {
    message: "must be configured explicitly in production",
  });

// Outside production a manifest of this machine is taken over http.
const publicUrl = isProduction ? requiredProductionPublicUrl : requiredUrl;

const serviceUrl = requiredUrl
  .default(`https://${platformHosts.public.api_edge}`)
  .transform(asBase);

/**
 * What the server runs on, checked once as it starts. Never read from browser code, which has `public-env.ts`.
 */
const ServerEnvSchema = z.object({
  NEXT_PUBLIC_TILES_MANIFEST_URL: publicUrl.optional(),
  NEXT_PUBLIC_PARCEL_EDGE_BASE_URL: requiredProductionPublicUrl,
  NEXT_PUBLIC_BUILDING_EDGE_BASE_URL: requiredProductionPublicUrl,
  NEXT_PUBLIC_PROFILE_EDGE_BASE_URL: requiredProductionPublicUrl,
  NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL: requiredProductionPublicUrl,
  NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL: requiredProductionPublicUrl,
  NEXT_PUBLIC_PLATFORM_API_BASE_URL: requiredProductionPublicUrl,
  // The platform's services as the server asks them: in AWS their names inside the VPC, over http.
  FOUNDATION_PLATFORM_LISTING_API_URL: serviceUrl,
  FOUNDATION_PLATFORM_MEMBER_API_URL: serviceUrl,
  // Where AWS signs what this web shows the member API of its role (lib/platform/role-token.ts). Only a task there has it.
  AWS_REGION: z.string().optional(),
  // This web's bearer on the member API's sign-in routes when its role's token is not taken (infra/aws member-api.tf
  // member_sign_in_caller). Outside production it may be absent, and nobody signs in on our own page then.
  FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER: isProduction
    ? z.string().trim().min(1)
    : z.string().optional(),
  // Public (every page's map script carries it), but read at run time so one image serves every environment; the
  // root layout renders per request.
  NAVER_MAPS_CLIENT_ID: requiredPublicClientId,
  ZITADEL_ISSUER: isProduction ? requiredProductionPublicUrl : requiredUrl,
  ZITADEL_CLIENT_ID: requiredZitadelIdentifier,
  // Only this server exchanges and renews the members' tokens, so it proves which client it is. A local Zitadel's client
  // has none.
  ZITADEL_CLIENT_SECRET: isProduction ? z.string().min(1) : z.string().min(1).optional(),
  ZITADEL_AUDIENCE: requiredZitadelIdentifier,
  // The members' organization (identity results member_org_id): sign-in and registration use its policy and providers.
  // A local Zitadel has none, so outside production it may be absent and the instance's default applies.
  ZITADEL_ORGANIZATION_ID: isProduction
    ? requiredZitadelIdentifier
    : requiredZitadelIdentifier.optional(),
  ZITADEL_REDIRECT_URI: isProduction ? requiredProductionPublicUrl : requiredUrl,
  // The gongzzang database: sessions and rate windows (lib/session/db.ts).
  DATABASE_URL: isProduction ? requiredProductionDatabaseUrl : requiredUrl,
  // The most connections the web holds of it: its task's, set from the platform's database budget
  // (database.connection_budget gongzzang_web, infra/aws gongzzang.tf). Required in production; a local run takes 2.
  DB_POOL_MAX: isProduction ? poolSize : poolSize.default(2),
  // Where customers' mail is received (the platform contract's member_api.inquiry.address), absent until it is: the
  // pages show no way to ask before that (screens/inquiry.tsx).
  INQUIRY_ADDRESS: z.preprocess((value) => value || undefined, z.email().optional()),
  // The header the platform's front names each visitor's address in, `ip:port` (infra/aws gongzzang.tf). Absent, the web
  // counts by the nearest hop (lib/http/client-address.ts).
  VIEWER_ADDRESS_HEADER: z.string().min(1).optional(),
  // Which web image this is, as the first digits of its digest (infra/aws gongzzang.tf): a screen's fault names it.
  WEB_RELEASE: z.string().regex(SHAPE.release).optional(),
  // Our load test's token (the platform's gongzzang_app.load_token_source): a request carrying it skips the rate
  // limits (lib/ratelimit.ts). Absent, nothing is skipped.
  GONGZZANG_LOAD_TOKEN: z.string().min(1).optional(),
});

const parsed = ServerEnvSchema.safeParse({
  ...publicEnv,
  FOUNDATION_PLATFORM_LISTING_API_URL: process.env.FOUNDATION_PLATFORM_LISTING_API_URL,
  FOUNDATION_PLATFORM_MEMBER_API_URL: process.env.FOUNDATION_PLATFORM_MEMBER_API_URL,
  AWS_REGION: process.env.AWS_REGION,
  FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER: process.env.FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER,
  NAVER_MAPS_CLIENT_ID: process.env.NAVER_MAPS_CLIENT_ID,
  INQUIRY_ADDRESS: process.env.INQUIRY_ADDRESS,
  ZITADEL_ISSUER: process.env.ZITADEL_ISSUER,
  ZITADEL_CLIENT_ID: process.env.ZITADEL_CLIENT_ID,
  ZITADEL_CLIENT_SECRET: process.env.ZITADEL_CLIENT_SECRET,
  ZITADEL_AUDIENCE: process.env.ZITADEL_AUDIENCE,
  ZITADEL_ORGANIZATION_ID: process.env.ZITADEL_ORGANIZATION_ID,
  ZITADEL_REDIRECT_URI: process.env.ZITADEL_REDIRECT_URI,
  DATABASE_URL: process.env.DATABASE_URL,
  DB_POOL_MAX: process.env.DB_POOL_MAX,
  VIEWER_ADDRESS_HEADER: process.env.VIEWER_ADDRESS_HEADER,
  WEB_RELEASE: process.env.WEB_RELEASE,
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
export const env = parsed.data;
export type Env = z.infer<typeof ServerEnvSchema>;
