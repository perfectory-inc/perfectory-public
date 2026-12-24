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

export type GeneratedApiProxyRoutePolicy = {
  readonly kind: "exact" | "prefix" | "template";
  readonly targetPath: string;
  readonly methods: readonly ("GET" | "POST" | "PUT" | "PATCH" | "DELETE")[];
  readonly exposureClass: "public_derived" | "authenticated_user" | "privileged";
  readonly requiredRoles: readonly string[];
  readonly rate?: {
    readonly keyPrefix: string;
    readonly keyStrategy: "session_sub";
    readonly limit: number;
    readonly windowSec: number;
    readonly problemType: string;
  };
};

export const GENERATED_API_PROXY_ROUTE_POLICIES: readonly GeneratedApiProxyRoutePolicy[] = [
  {
    kind: "exact",
    targetPath: "listings",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "listings/:id",
    methods: ["PUT"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "listings/:id/newest",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "listings",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "listings/:id",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "listings/:id/photos",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "listings/:id/reports",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "listings/photos",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "listings/photos/:upload_id",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "listings/mine",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "listings/:id",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "listings/:id/bookmark",
    methods: ["POST", "DELETE"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/notifications",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/notifications/unread-count",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "me/notifications/:id/read",
    methods: ["PATCH"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/notifications/mark-all-read",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/bookmarks",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/memberships",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "members/me",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/claims",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/claims",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "me/claims/:claim_id/papers",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/documents",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "me/documents/:document_id",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "organizations/:organization_id/members",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "organizations/:organization_id/members/:member_id",
    methods: ["PATCH"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "organizations/:organization_id/members/:member_id",
    methods: ["DELETE"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "organizations/:organization_id/invite",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "organizations/:organization_id/invite",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "invites/:code",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "template",
    targetPath: "invites/:code/join",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/identity-verifications",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/membership",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/sign-up",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/identity",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/return",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:privileged-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/consents",
    methods: ["GET"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-read",
      keyStrategy: "session_sub",
      limit: 1200,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
  {
    kind: "exact",
    targetPath: "me/consents",
    methods: ["POST"],
    exposureClass: "authenticated_user",
    requiredRoles: [],
    rate: {
      keyPrefix: "api-proxy:authenticated-write",
      keyStrategy: "session_sub",
      limit: 300,
      windowSec: 60,
      problemType: "proxy/too-many-requests",
    },
  },
];
