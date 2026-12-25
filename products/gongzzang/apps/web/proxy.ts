import { randomBytes } from "node:crypto";
import { type NextRequest, NextResponse } from "next/server";
import { readDataOrigins } from "@/lib/browser-data-origins";
import { env } from "@/lib/env";
import { clientAddress } from "@/lib/http/client-address";
import { problem } from "@/lib/http/problem";
import { tStatic } from "@/lib/i18n/static";
import {
  GENERATED_AUTH_RATE_ROUTE_POLICIES,
  GENERATED_PAGE_ROUTE_POLICIES,
  GENERATED_PUBLIC_MAP_ROUTE_POLICIES,
} from "@/lib/policies/traffic-auth-policy.generated";
import { checkRate } from "@/lib/ratelimit";
import { API, AUTH_PATH_PREFIX, INVITE_PATH_PREFIX, ROUTES } from "@/lib/routes";
import { SID_COOKIE_NAME } from "@/lib/session/cookie";
import { hasAnyRole } from "@/lib/session/roles";
import { getSession, type SessionData } from "@/lib/session/store";
import { HERE_HEADER, sanitizeReturnTo } from "@/lib/url";

// foundation-platform manifest 채택 후 — 우리 origin 의 PMTiles/SW prefix
// 모두 폐기. 클라가 foundation-platform manifest 를 읽고, 표준 mapbox-gl `type:"vector"`
// source 의 tile URL 은 manifest.tiles_url_template 이 결정한다.
//
// `/fonts` — Pretendard variable subset CSS + woff2 정적 자산 (모든 페이지에 필요).
// The metadata files Next serves (app/robots.ts, sitemap.ts, opengraph-image.png): search engines and link previews
// read them without a session.
const PUBLIC_PATHS = [
  ROUTES.login,
  ROUTES.forbidden,
  ROUTES.busy,
  // An invite opens for anyone: it says a brokerage calls before it asks for a sign-in.
  INVITE_PATH_PREFIX,
  AUTH_PATH_PREFIX,
  "/fonts",
  "/robots.txt",
  "/sitemap.xml",
  "/opengraph-image.png",
];

type PublicMapRoutePolicy = {
  kind: "exact" | "prefix";
  path: string;
  exposure: {
    class: "public_derived";
    allowedDataClasses: readonly string[];
    rawRecordAccess: "forbidden";
    bulkExport: "forbidden";
  };
  rate: {
    keyPrefix: string;
    limit: number;
    windowSec: number;
  };
};

type AuthRateRoutePolicy = {
  path: string;
  methods: readonly string[];
  rate: {
    keyPrefix: string;
    keyStrategy: "client_ip" | "session_or_anon";
    limit: number;
    windowSec: number;
    problemType: string;
  };
};

type PageRoutePolicy =
  | {
      kind: "exact";
      path: string;
      requiredRoles: readonly string[];
    }
  | {
      kind: "prefix";
      path: string;
      requiredRoles: readonly string[];
    }
  | {
      kind: "prefix_suffix";
      prefix: string;
      suffix: string;
      requiredRoles: readonly string[];
    };

function resolveAuthPath(pathSource: string): string {
  switch (pathSource) {
    case "API.auth.login":
      return API.auth.login;
    case "API.auth.callback":
      return API.auth.callback;
    case "API.auth.refresh":
      return API.auth.refresh;
    case "API.auth.logout":
      return API.auth.logout;
    case "API.auth.signIn":
      return API.auth.signIn;
    case "API.auth.signInIdp":
      return API.auth.signInIdp;
    case "API.auth.signInIdpDone":
      return API.auth.signInIdpDone;
    case "API.auth.identity":
      return API.auth.identity;
    case "API.auth.identityFinish":
      return API.auth.identityFinish;
    case "API.auth.passwordNew":
      return API.auth.passwordNew;
    default:
      throw new Error(`Unknown auth rate route policy path source: ${pathSource}`);
  }
}

// The registry declares no page path source now; a new one adds its case here.
function resolvePagePathSource(pathSource: string): string {
  throw new Error(`Unknown page route policy path source: ${pathSource}`);
}

// The pages anyone browses (the registry's public routes); a new one adds its path source here.
function resolvePublicMapPath(pathSource: string): string {
  switch (pathSource) {
    case "ROUTES.listings.index":
      return ROUTES.listings.index;
    case "ROUTES.complexes.index":
      return ROUTES.complexes.index;
    default:
      throw new Error(`Unknown public map route policy path source: ${pathSource}`);
  }
}

const AUTH_RATE_ROUTE_POLICIES: readonly AuthRateRoutePolicy[] =
  GENERATED_AUTH_RATE_ROUTE_POLICIES.map((policy) => ({
    path: resolveAuthPath(policy.pathSource),
    methods: policy.methods,
    rate: policy.rate,
  }));

const PAGE_ROUTE_POLICIES: readonly PageRoutePolicy[] = GENERATED_PAGE_ROUTE_POLICIES.map(
  (policy) => {
    if (policy.kind === "prefix_suffix") {
      const prefix = policy.prefix ?? resolvePagePathSource(policy.prefixSource ?? "");
      return {
        kind: policy.kind,
        prefix: `${prefix}/`,
        suffix: policy.suffix ?? "",
        requiredRoles: policy.requiredRoles,
      };
    }

    return {
      kind: policy.kind,
      path: policy.path ?? resolvePagePathSource(policy.pathSource ?? ""),
      requiredRoles: policy.requiredRoles,
    };
  },
);

const PUBLIC_MAP_ROUTE_POLICIES: readonly PublicMapRoutePolicy[] =
  GENERATED_PUBLIC_MAP_ROUTE_POLICIES.map((policy) => ({
    kind: policy.kind,
    path: resolvePublicMapPath(policy.pathSource),
    exposure: policy.exposure,
    rate: policy.rate,
  }));

function getPublicMapRoutePolicy(pathname: string): PublicMapRoutePolicy | undefined {
  return PUBLIC_MAP_ROUTE_POLICIES.find((policy) => {
    if (policy.kind === "exact") return pathname === policy.path;
    return pathname === policy.path || pathname.startsWith(`${policy.path}/`);
  });
}

function getAuthRateRoutePolicy(pathname: string, method: string): AuthRateRoutePolicy | undefined {
  return AUTH_RATE_ROUTE_POLICIES.find(
    (policy) => pathname === policy.path && policy.methods.includes(method),
  );
}

function getPageRoutePolicy(pathname: string): PageRoutePolicy | undefined {
  return PAGE_ROUTE_POLICIES.find((policy) => {
    if (policy.kind === "exact") return pathname === policy.path;
    if (policy.kind === "prefix") {
      return pathname === policy.path || pathname.startsWith(`${policy.path}/`);
    }
    return pathname.startsWith(policy.prefix) && pathname.endsWith(policy.suffix);
  });
}

function isPublic(pathname: string): boolean {
  return (
    getPublicMapRoutePolicy(pathname) !== undefined ||
    PUBLIC_PATHS.some((p) => pathname === p || pathname.startsWith(`${p}/`))
  );
}

/** Where a person tries again: the address they opened, or the page their form was on (a referrer gives only its path). */
function tryAgainAt(req: NextRequest): string {
  if (req.method === "GET") return `${req.nextUrl.pathname}${req.nextUrl.search}`;
  const referrer = req.headers.get("referer");
  if (!referrer || !URL.canParse(referrer)) return ROUTES.login;
  const { pathname, search } = new URL(referrer);
  return `${pathname}${search}`;
}

/** Too many requests: a browser tab goes to the page that says so; a script or a crawler gets the 429 itself. */
function rateLimited(req: NextRequest, type: string): NextResponse {
  if (req.headers.get("sec-fetch-dest") === "document") {
    const busy = new URL(ROUTES.busy, req.url);
    busy.searchParams.set("to", tryAgainAt(req));
    return NextResponse.redirect(busy, 303);
  }
  return problem({
    type,
    title: tStatic("server.proxy.rateLimitedTitle"),
    status: 429,
    detail: tStatic("server.proxy.retryLaterDetail"),
    instance: req.nextUrl.pathname,
  }).toResponse() as unknown as NextResponse;
}

async function checkAuthRateLimit(req: NextRequest): Promise<NextResponse | null> {
  const policy = getAuthRateRoutePolicy(req.nextUrl.pathname, req.method);
  if (!policy) return null;

  const r = await checkRate(
    resolveAuthRateKey(req, policy),
    policy.rate.limit,
    policy.rate.windowSec,
    req.headers,
  );
  if (r.allowed) return null;

  return rateLimited(req, policy.rate.problemType);
}

function resolveAuthRateKey(req: NextRequest, policy: AuthRateRoutePolicy): string {
  const subject =
    policy.rate.keyStrategy === "session_or_anon"
      ? (req.cookies.get(SID_COOKIE_NAME)?.value ?? "anon")
      : clientAddress(req.headers);
  return `${policy.rate.keyPrefix}:${subject}`;
}

async function checkPublicMapRateLimit(req: NextRequest): Promise<NextResponse | null> {
  const policy = getPublicMapRoutePolicy(req.nextUrl.pathname);
  if (!policy) return null;

  const r = await checkRate(
    `${policy.rate.keyPrefix}:${clientAddress(req.headers)}`,
    policy.rate.limit,
    policy.rate.windowSec,
    req.headers,
  );
  if (r.allowed) return null;

  return rateLimited(req, "map/too-many-public-marker-requests");
}

// A listing photo is put straight to the photo store (a presigned PUT) and its owner sees it there (a signed GET).
const PHOTO_STORE = "https://*.r2.cloudflarestorage.com";

function buildCspHeader(nonce: string): string {
  const isDev = process.env.NODE_ENV !== "production";

  // The map, panel and photo hosts the browser reads directly; the layout's preconnect hints read
  // the same list (lib/browser-data-origins.ts).
  const dataOrigins = readDataOrigins().join(" ");
  // Dev: Naver Maps gl 이 일부 tile/cursor 를 HTTP 로 요청 (legacy) → http:/https: 둘 다 허용.
  // Production: SP6-iam-infra 가 strict allowlist 정리.
  const imgSrc = isDev
    ? "'self' data: blob: http: https:"
    : `'self' data: blob: https://*.map.naver.com https://map.naver.com https://*.map.naver.net https://map.naver.net https://*.pstatic.net ${PHOTO_STORE} ${dataOrigins}`;
  const connectSrc = isDev
    ? `'self' ${env.ZITADEL_ISSUER} http: https: ${dataOrigins}`
    : `'self' ${env.ZITADEL_ISSUER} https://*.map.naver.com https://*.map.naver.net https://*.naver.com https://*.navercorp.com https://*.pstatic.net ${PHOTO_STORE} ${dataOrigins}`;

  // Naver Maps gl 이 WebGL + eval 사용 → 'unsafe-eval' 필수.
  // 'unsafe-inline' 은 두지 않는다: nonce 가 있으면 CSP2+ 브라우저는 어차피 무시하고, nonce 없는 인라인 스크립트는 막혀야 한다.
  return [
    `default-src 'self'`,
    // Naver Maps SDK 는 지도 화면이 부르고 서브모듈은 SDK 가 스스로 더 부른다. strict-dynamic 대신 명시적 allowlist + nonce + unsafe-eval (gl WebGL 필수) 조합.
    // Naver gl SDK 는 nrbe.map.naver.net (style json) + auth 등 일부 리소스를 HTTP 로 호출하므로 dev 에서는 http: 도 허용.
    isDev
      ? `script-src 'self' 'nonce-${nonce}' 'unsafe-eval' http: https:`
      : `script-src 'self' 'nonce-${nonce}' 'unsafe-eval' https://oapi.map.naver.com https://*.map.naver.net https://*.pstatic.net`,
    `worker-src 'self' blob:`,
    `style-src 'self' 'unsafe-inline'`,
    `img-src ${imgSrc}`,
    `font-src 'self' data:`,
    `connect-src ${connectSrc}`,
    `frame-ancestors 'none'`,
    `base-uri 'self'`,
    `form-action 'self' ${env.ZITADEL_ISSUER}`,
  ].join("; ");
}

function nextWithSecurityHeaders(reqHeaders: Headers, cspHeader: string): NextResponse {
  const res = NextResponse.next({ request: { headers: reqHeaders } });
  res.headers.set("Content-Security-Policy", cspHeader);
  return res;
}

/** The menus a visitor may press: the address stays and the members' layout says to sign in there. */
const asksToSignIn = (pathname: string): boolean =>
  pathname === ROUTES.listings.new ||
  pathname === ROUTES.me.index ||
  pathname.startsWith(`${ROUTES.me.index}/`);

/** No session: a menu says to sign in where it stands, any other page goes to the sign-in. */
function withoutSession(req: NextRequest, reqHeaders: Headers, cspHeader: string): NextResponse {
  return asksToSignIn(req.nextUrl.pathname)
    ? nextWithSecurityHeaders(reqHeaders, cspHeader)
    : redirectToLogin(req);
}

function redirectWithSecurityHeaders(url: URL, cspHeader: string): NextResponse {
  const res = NextResponse.redirect(url);
  res.headers.set("Content-Security-Policy", cspHeader);
  return res;
}

const hereOf = ({ nextUrl }: NextRequest): string => `${nextUrl.pathname}${nextUrl.search}`;

function redirectToLogin(req: NextRequest): NextResponse {
  const loginUrl = new URL(ROUTES.login, req.url);
  loginUrl.searchParams.set("returnTo", sanitizeReturnTo(hereOf(req)));
  return NextResponse.redirect(loginUrl);
}

/**
 * Next.js 16 `proxy` — *모든 request* 의 auth gate + CSP nonce + rate limit.
 *
 * Next.js 16 부터 `middleware.ts` → `proxy.ts` 로 rename (deprecated).
 * runtime = `nodejs` (configurable 안 됨) — `node:crypto` / Postgres 직접 사용 가능.
 * 본 file 이 `apps/web/proxy.ts` + `proxy` 이름 export 일 때만 Next.js 가 자동 invoke.
 */
export async function proxy(req: NextRequest) {
  const url = req.nextUrl;

  // 1. Rate limit
  const rateBlocked = await checkAuthRateLimit(req);
  if (rateBlocked) return rateBlocked;
  const publicMapRateBlocked = await checkPublicMapRateLimit(req);
  if (publicMapRateBlocked) return publicMapRateBlocked;

  // 2. CSP nonce 주입
  const nonce = randomBytes(16).toString("base64");
  const cspHeader = buildCspHeader(nonce);
  const reqHeaders = new Headers(req.headers);
  // Next 는 요청의 Content-Security-Policy 에서 'nonce-…' 를 읽어 자기 스크립트에 붙인다
  // (Next 16 「Content Security Policy」 가이드). 응답에만 두면 `next start` 에서는 못 본다.
  reqHeaders.set("Content-Security-Policy", cspHeader);
  reqHeaders.set(HERE_HEADER, hereOf(req));

  // 3. Auth gate
  if (url.pathname === ROUTES.home) {
    return redirectWithSecurityHeaders(new URL(ROUTES.listings.index, req.url), cspHeader);
  }

  if (isPublic(url.pathname) && !asksToSignIn(url.pathname)) {
    return nextWithSecurityHeaders(reqHeaders, cspHeader);
  }

  const sid = req.cookies.get(SID_COOKIE_NAME)?.value;
  if (!sid) {
    return withoutSession(req, reqHeaders, cspHeader);
  }

  const session: SessionData | null = await getSession(sid);
  if (!session) {
    const res = withoutSession(req, reqHeaders, cspHeader);
    res.cookies.delete(SID_COOKIE_NAME);
    return res;
  }

  const pageRoutePolicy = getPageRoutePolicy(url.pathname);
  if (pageRoutePolicy && !hasAnyRole(session, pageRoutePolicy.requiredRoles)) {
    return NextResponse.redirect(new URL(ROUTES.forbidden, req.url));
  }

  return nextWithSecurityHeaders(reqHeaders, cspHeader);
}

export const config = {
  // `/api/platform` guards itself (its route.ts): run here, Next.js would hold each uploaded file once more.
  matcher: ["/((?!_next/static|_next/image|favicon.ico|api/platform/).*)"],
};
