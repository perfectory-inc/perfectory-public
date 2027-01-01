import { randomBytes } from "node:crypto";
import { RELAY_BASE } from "@perfectory/platform";
import { REQUEST_ID } from "@perfectory/web-session/request-id";
import { type NextRequest, NextResponse, type ProxyConfig } from "next/server";
import { readDataOrigins } from "@/lib/browser-data-origins";
import { env } from "@/lib/env";
import { clientAddress } from "@/lib/http/client-address";
import { problem } from "@/lib/http/problem";
import { tStatic } from "@/lib/i18n/static";
import { numberOf } from "@/lib/platform/request-number";
import { checkRate } from "@/lib/ratelimit";
import { API, AUTH_PATH_PREFIX, INVITE_PATH_PREFIX, ROUTES } from "@/lib/routes";
import { members } from "@/lib/session/members";
import { fromOurSite } from "@/lib/site-origin";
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
  // Who joins or has lost their password verifies who they are before they can sign in.
  ROUTES.identityReturn,
  ROUTES.terms,
  ROUTES.privacy,
  ROUTES.company,
  ROUTES.sources,
  AUTH_PATH_PREFIX,
  // A screen breaks for a guest as well.
  API.faults,
  "/fonts",
  "/robots.txt",
  "/sitemap.xml",
  "/opengraph-image.png",
];

/** A minute's requests from one address: far above what an office behind one address does by hand. */
const PER_MINUTE = { page: 1200, auth: 300, newPassword: 30, faults: 300 } as const;

/** The page anyone browses that `pathname` is under, if any. */
function publicPage(pathname: string): string | undefined {
  const { index } = ROUTES.listings;
  if (pathname === index || pathname.startsWith(`${index}/`)) return index;
  return pathname === ROUTES.complexes.index ? pathname : undefined;
}

/** The address as the router reads it: `/%6cogin` opens `/login`, so it is counted as it. */
function routed(pathname: string): string {
  try {
    return decodeURIComponent(pathname);
  } catch {
    return pathname;
  }
}

/** The container's health check reads robots.txt, and the page that says "too many" is not refused in turn. */
const uncounted = (pathname: string): boolean =>
  pathname === "/robots.txt" || pathname === ROUTES.busy || pathname.startsWith("/fonts/");

/** What `req` is counted against: whose requests, how many a minute, and the 429 it answers past them. */
function rateOf(req: NextRequest): { key: string; limit: number; type: string } | undefined {
  const pathname = routed(req.nextUrl.pathname);
  if (pathname.startsWith(`${AUTH_PATH_PREFIX}/`)) {
    // Each of our own addresses by itself, and whatever else is asked for there together.
    const path = Object.values(API.auth).find((ours) => ours === pathname) ?? AUTH_PATH_PREFIX;
    return {
      key: `${path}:${clientAddress(req.headers)}`,
      limit: path === API.auth.passwordNew ? PER_MINUTE.newPassword : PER_MINUTE.auth,
      type: "auth/too-many-requests",
    };
  }
  if (pathname === API.faults) {
    return {
      key: `${API.faults}:${clientAddress(req.headers)}`,
      limit: PER_MINUTE.faults,
      type: "faults/too-many-requests",
    };
  }
  if (uncounted(pathname)) return undefined;
  const page = publicPage(pathname);
  // Every page nobody browses, and every address that is none of ours, together.
  return {
    key: `${page ?? "page"}:${clientAddress(req.headers)}`,
    limit: PER_MINUTE.page,
    type: page ? "map/too-many-public-marker-requests" : "page/too-many-requests",
  };
}

function isPublic(pathname: string): boolean {
  return (
    publicPage(pathname) !== undefined ||
    PUBLIC_PATHS.some((p) => pathname === p || pathname.startsWith(`${p}/`))
  );
}

/**
 * Whether it asks to change something and no page of ours sent it. A browser sends the session's cookie along whoever
 * asks, so this is refused at every address, one of a route yet to be written too.
 */
const writesFromElsewhere = (req: NextRequest): boolean =>
  req.method !== "GET" && req.method !== "HEAD" && !fromOurSite(req);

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

// A listing photo is put straight to the photo store (a presigned PUT), and seen at the edge like every other photo.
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
    : `'self' data: blob: https://*.map.naver.com https://map.naver.com https://*.map.naver.net https://map.naver.net https://*.pstatic.net ${dataOrigins}`;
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
    `object-src 'none'`,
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
  // What a screen gives for a step of signing in or out that failed (lib/api/not-done.tsx).
  res.headers.set(REQUEST_ID, numberOf(reqHeaders));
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

/** The site's own address opens the map. The browser keeps the way there for a day: who comes again makes one trip less. */
function toMap(req: NextRequest): NextResponse {
  const map = new URL(`${ROUTES.listings.index}${req.nextUrl.search}`, req.url);
  return NextResponse.redirect(map, { headers: { "Cache-Control": "public, max-age=86400" } });
}

const hereOf = ({ nextUrl }: NextRequest): string => `${nextUrl.pathname}${nextUrl.search}`;

function redirectToLogin(req: NextRequest): NextResponse {
  const loginUrl = new URL(ROUTES.login, req.url);
  loginUrl.searchParams.set("returnTo", sanitizeReturnTo(hereOf(req)));
  return NextResponse.redirect(loginUrl);
}

/**
 * Next.js 16 `proxy` — *모든 request* 의 출처 + rate limit + CSP nonce + auth gate.
 *
 * Next.js 16 부터 `middleware.ts` → `proxy.ts` 로 rename (deprecated).
 * runtime = `nodejs` (configurable 안 됨) — `node:crypto` / Postgres 직접 사용 가능.
 * 데이터베이스는 세션을 읽을 때만 묻고, 답하지 않아도 화면을 연다.
 * 본 file 이 `apps/web/proxy.ts` + `proxy` 이름 export 일 때만 Next.js 가 자동 invoke.
 */
export async function proxy(req: NextRequest) {
  const url = req.nextUrl;

  // 1. 출처
  if (writesFromElsewhere(req)) {
    return problem({
      type: "page/other-origin",
      title: tStatic("server.proxy.routeNotAllowedTitle"),
      status: 403,
      instance: url.pathname,
    }).toResponse();
  }
  // The relay does the rest itself (its route.ts).
  if (url.pathname.startsWith(`${RELAY_BASE}/`)) return NextResponse.next();

  // 2. Rate limit
  const rate = rateOf(req);
  if (rate && !checkRate(rate.key, rate.limit, req.headers)) return rateLimited(req, rate.type);

  if (url.pathname === ROUTES.home) return toMap(req);

  // 3. CSP nonce 주입
  const nonce = randomBytes(16).toString("base64");
  const cspHeader = buildCspHeader(nonce);
  const reqHeaders = new Headers(req.headers);
  // Next 는 요청의 Content-Security-Policy 에서 'nonce-…' 를 읽어 자기 스크립트에 붙인다
  // (Next 16 「Content Security Policy」 가이드). 응답에만 두면 `next start` 에서는 못 본다.
  reqHeaders.set("Content-Security-Policy", cspHeader);
  reqHeaders.set(HERE_HEADER, hereOf(req));

  // 4. Auth gate
  if (isPublic(url.pathname) && !asksToSignIn(url.pathname)) {
    return nextWithSecurityHeaders(reqHeaders, cspHeader);
  }

  // Whose session cannot be read is let by: the page reads it too, and says what it could not show.
  const session = await members
    .read(req.cookies.get(members.cookieName)?.value)
    .catch(() => undefined);
  if (session === null) {
    const res = withoutSession(req, reqHeaders, cspHeader);
    res.headers.append("Set-Cookie", members.signedOutCookie);
    return res;
  }

  return nextWithSecurityHeaders(reqHeaders, cspHeader);
}

export const config = {
  matcher: [
    "/((?!_next/static|_next/image|favicon.ico|api/platform/).*)",
    // Of the relay's, what a page of ours sent goes by: run here, Next.js would hold each uploaded file once more.
    {
      source: "/api/platform/:path*",
      missing: [{ type: "header", key: "sec-fetch-site", value: "same-origin" }],
    },
  ],
} satisfies ProxyConfig;
