// Generated from contracts/traffic-auth-policy-registry.v1.json.
// Run `cargo run -p gongzzang-api --bin generate-traffic-auth-policy` after editing the registry.

export type GeneratedAuthRateRoutePolicy = {
  readonly pathSource: string;
  readonly methods: readonly ("GET" | "POST")[];
  readonly rate: {
    readonly keyPrefix: string;
    readonly keyStrategy: "client_ip" | "session_or_anon";
    readonly limit: number;
    readonly windowSec: number;
    readonly problemType: string;
  };
};

export const GENERATED_AUTH_RATE_ROUTE_POLICIES: readonly GeneratedAuthRateRoutePolicy[] = [
  {
    pathSource: "API.auth.login",
    methods: ["POST"],
    rate: {
      keyPrefix: "auth:login",
      keyStrategy: "client_ip",
      limit: 300,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
  {
    pathSource: "API.auth.callback",
    methods: ["GET"],
    rate: {
      keyPrefix: "auth:callback",
      keyStrategy: "client_ip",
      limit: 300,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
  {
    pathSource: "API.auth.refresh",
    methods: ["POST"],
    rate: {
      keyPrefix: "auth:refresh",
      keyStrategy: "session_or_anon",
      limit: 300,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
  {
    pathSource: "API.auth.logout",
    methods: ["POST", "GET"],
    rate: {
      keyPrefix: "auth:logout",
      keyStrategy: "client_ip",
      limit: 300,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
  {
    pathSource: "API.auth.signIn",
    methods: ["POST"],
    rate: {
      keyPrefix: "auth:sign-in",
      keyStrategy: "client_ip",
      limit: 300,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
  {
    pathSource: "API.auth.signInIdp",
    methods: ["POST"],
    rate: {
      keyPrefix: "auth:sign-in-idp",
      keyStrategy: "client_ip",
      limit: 300,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
  {
    pathSource: "API.auth.signInIdpDone",
    methods: ["GET"],
    rate: {
      keyPrefix: "auth:sign-in-idp-done",
      keyStrategy: "client_ip",
      limit: 300,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
  {
    pathSource: "API.auth.identity",
    methods: ["POST"],
    rate: {
      keyPrefix: "auth:sign-in-identity",
      keyStrategy: "client_ip",
      limit: 300,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
  {
    pathSource: "API.auth.identityFinish",
    methods: ["POST"],
    rate: {
      keyPrefix: "auth:sign-in-identity-finish",
      keyStrategy: "client_ip",
      limit: 300,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
  {
    pathSource: "API.auth.passwordNew",
    methods: ["POST"],
    rate: {
      keyPrefix: "auth:sign-in-password-new",
      keyStrategy: "client_ip",
      limit: 30,
      windowSec: 60,
      problemType: "auth/too-many-requests",
    },
  },
];

export type GeneratedPageRoutePolicy = {
  readonly kind: "exact" | "prefix" | "prefix_suffix";
  readonly path?: string;
  readonly pathSource?: string;
  readonly prefix?: string;
  readonly prefixSource?: string;
  readonly suffix?: string;
  readonly requiredRoles: readonly string[];
};

export const GENERATED_PAGE_ROUTE_POLICIES: readonly GeneratedPageRoutePolicy[] = [
  {
    kind: "prefix",
    path: "/admin",
    requiredRoles: ["Admin", "Operator"],
  },
];

export type GeneratedPublicMapRoutePolicy = {
  readonly kind: "exact" | "prefix";
  readonly pathSource: string;
  readonly exposure: {
    readonly class: "public_derived";
    readonly allowedDataClasses: readonly string[];
    readonly rawRecordAccess: "forbidden";
    readonly bulkExport: "forbidden";
  };
  readonly rate: {
    readonly keyPrefix: string;
    readonly limit: number;
    readonly windowSec: number;
  };
};

export const GENERATED_PUBLIC_MAP_ROUTE_POLICIES: readonly GeneratedPublicMapRoutePolicy[] = [
  {
    kind: "prefix",
    pathSource: "ROUTES.listings.index",
    exposure: {
      class: "public_derived",
      allowedDataClasses: ["public_listing", "public_parcel_fact", "public_industrial_complex"],
      rawRecordAccess: "forbidden",
      bulkExport: "forbidden",
    },
    rate: { keyPrefix: "public-page:listings", limit: 1200, windowSec: 60 },
  },
  {
    kind: "exact",
    pathSource: "ROUTES.complexes.index",
    exposure: {
      class: "public_derived",
      allowedDataClasses: ["public_listing", "public_parcel_fact", "public_industrial_complex"],
      rawRecordAccess: "forbidden",
      bulkExport: "forbidden",
    },
    rate: { keyPrefix: "public-page:complexes", limit: 1200, windowSec: 60 },
  },
];
