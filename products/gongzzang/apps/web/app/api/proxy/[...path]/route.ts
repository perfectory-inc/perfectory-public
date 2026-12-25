import type { Options as KyOptions } from "ky";
import { type NextRequest, NextResponse } from "next/server";
import { getTranslations } from "next-intl/server";
import { clientAddress } from "@/lib/http/client-address";
import { problem } from "@/lib/http/problem";
import { GENERATED_API_PROXY_ROUTE_POLICIES } from "@/lib/policies/traffic-auth-policy.generated";
import { checkRate, LOAD_TOKEN_HEADER } from "@/lib/ratelimit";
import { createServerApi } from "@/lib/server-api";
import { SID_COOKIE_NAME } from "@/lib/session/cookie";
import { createMemberApi } from "@/lib/session/member-api";
import { freshSession, RefreshUnavailableError } from "@/lib/session/refresh";
import { hasAnyRole } from "@/lib/session/roles";
import { getSession, type SessionData } from "@/lib/session/store";

const BODY_METHODS = new Set(["POST", "PUT", "PATCH"]);

async function resolveSession(req: NextRequest): Promise<SessionData | null> {
  const sid = req.cookies.get(SID_COOKIE_NAME)?.value;
  if (!sid) return null;

  const session = await getSession(sid);
  // 만료됐거나 곧 끝나는 access token 은 중계하기 전에 서버에서 갱신한다(W-4).
  return session ? freshSession(sid, session) : null;
}

function createRequestId(req: NextRequest): string {
  return (
    req.headers.get("x-request-id") ??
    `req_${(globalThis.crypto?.randomUUID?.() ?? Math.random().toString(36).slice(2)).replace(/-/g, "").slice(0, 26).toUpperCase()}`
  );
}

function searchParamsRecord(search: string): Record<string, string> | undefined {
  if (!search) return undefined;

  const searchParams: Record<string, string> = {};
  for (const [key, value] of new URLSearchParams(search).entries()) {
    searchParams[key] = value;
  }
  return searchParams;
}

/** The longest a passed-through call takes: a claim asks the tax office more than once (the API allows it 25 s). */
const UPSTREAM_TIMEOUT_MS = 30_000;

async function assignBody(req: NextRequest, requestInit: KyOptions): Promise<void> {
  if (!BODY_METHODS.has(req.method)) return;

  // A paper goes as the bytes it is.
  const mediaType = req.headers.get("content-type");
  if (mediaType && !mediaType.startsWith("application/json")) {
    requestInit.body = await req.arrayBuffer();
    requestInit.headers = { ...requestInit.headers, "content-type": mediaType };
    return;
  }

  try {
    requestInit.json = await req.json();
  } catch {
    // body 없는 요청 허용
  }
}

async function buildProxyRequestOptions(req: NextRequest, requestId: string): Promise<KyOptions> {
  const headers: Record<string, string> = { "x-request-id": requestId };
  // A listing edit names the version it changes; the platform answers 428 without it.
  const ifMatch = req.headers.get("if-match");
  if (ifMatch) headers["If-Match"] = ifMatch;
  // A new listing sent twice is made once.
  const idempotencyKey = req.headers.get("idempotency-key");
  if (idempotencyKey) headers["Idempotency-Key"] = idempotencyKey;
  // The API skips its rate limit for our load test's token too, so it goes on.
  const loadToken = req.headers.get(LOAD_TOKEN_HEADER);
  if (loadToken) headers[LOAD_TOKEN_HEADER] = loadToken;

  // throwHttpErrors=false: 4xx/5xx 도 정상 Response 로 받아 body 한 번만 읽음.
  // 기존 동작 (throw → catch → err.response.text()) 은 ky 가 error 생성 시 body 를
  // 내부 소비해서 "Body is unusable" 에러 발생. body single consumption 으로 우회.
  const requestInit: KyOptions = {
    method: req.method,
    headers,
    throwHttpErrors: false,
    timeout: UPSTREAM_TIMEOUT_MS,
    searchParams: searchParamsRecord(new URL(req.url).search),
  };

  await assignBody(req, requestInit);
  return requestInit;
}

async function readProxyBody(
  response: Response,
  contentType: string,
): Promise<string | ArrayBuffer> {
  return isBinaryProxyResponse(contentType) ? response.arrayBuffer() : response.text();
}

type ApiProxyRoutePolicy = (typeof GENERATED_API_PROXY_ROUTE_POLICIES)[number];

/**
 * 정책 경로를 URLPattern(WHATWG URL Pattern 표준, Node 24·Cloudflare Workers 내장)으로 한 번 컴파일한다.
 * 경로 조각을 손으로 비교하던 matcher 를 대신한다. `template` 의 `:name` 은 URLPattern 문법 그대로이고,
 * `exact`·`prefix` 는 글자 그대로 맞춘다(prefix 는 그 경로와 그 아래).
 */
function compileApiProxyRoutePattern(policy: ApiProxyRoutePolicy): URLPattern {
  if (policy.kind === "template") return new URLPattern({ pathname: `/${policy.targetPath}` });
  const literal = `/${policy.targetPath.replace(/[:*(){}?+\\]/g, "\\$&")}`;
  return new URLPattern({ pathname: policy.kind === "prefix" ? `${literal}{/*}?` : literal });
}

const API_PROXY_ROUTES = GENERATED_API_PROXY_ROUTE_POLICIES.map((policy) => ({
  policy,
  pattern: compileApiProxyRoutePattern(policy),
}));

/**
 * 요청 경로를 WHATWG URL 규칙으로 한 번 정규화한다(`.`·`..`·`%2e%2e` 조각 해석, 퍼센트 인코딩).
 * 정책을 찾는 경로와 백엔드로 보내는 경로가 같은 글자여야 한다: 정규화 전 경로로 정책을 고르고 그대로 넘기면
 * HTTP 클라이언트가 보낼 때 `..` 를 풀어 다른 백엔드 경로에 닿는다(공개 prefix 아래에 `../` 를 붙이는 식).
 */
function canonicalApiProxyPath(segments: string[]): string {
  return new URL(`/${segments.join("/")}`, "http://api-proxy.invalid").pathname;
}

function getApiProxyRoutePolicy(method: string, pathname: string): ApiProxyRoutePolicy | undefined {
  return API_PROXY_ROUTES.find(
    ({ policy, pattern }) =>
      (policy.methods as readonly string[]).includes(method) && pattern.test({ pathname }),
  )?.policy;
}

function sessionRequiredProblem(req: NextRequest, t: (key: string) => string): NextResponse {
  return problem({
    type: "proxy/session-required",
    title: t("sessionRequiredTitle"),
    status: 401,
    detail: t("sessionRequiredDetail"),
    instance: req.nextUrl.pathname,
  }).toResponse() as unknown as NextResponse;
}

function upstreamUnavailableProblem(req: NextRequest, t: (key: string) => string): NextResponse {
  return problem({
    type: "proxy/upstream-unavailable",
    title: t("backendUnavailableTitle"),
    status: 502,
    detail: t("retryLaterDetail"),
    instance: req.nextUrl.pathname,
  }).toResponse() as unknown as NextResponse;
}

function insufficientRoleProblem(req: NextRequest, t: (key: string) => string): NextResponse {
  return problem({
    type: "proxy/insufficient-role",
    title: t("insufficientRoleTitle"),
    status: 403,
    detail: t("insufficientRoleDetail"),
    instance: req.nextUrl.pathname,
  }).toResponse() as unknown as NextResponse;
}

function rateLimitedProblem(
  req: NextRequest,
  t: (key: string) => string,
  type: string,
): NextResponse {
  return problem({
    type,
    title: t("rateLimitedTitle"),
    status: 429,
    detail: t("retryLaterDetail"),
    instance: req.nextUrl.pathname,
  }).toResponse() as unknown as NextResponse;
}

async function enforceApiProxyExposure(
  req: NextRequest,
  policy: ApiProxyRoutePolicy,
  t: (key: string) => string,
): Promise<{ session: SessionData | null; response: NextResponse | null }> {
  if (policy.exposureClass === "public_derived") {
    return { session: null, response: null };
  }

  let session: SessionData | null;
  try {
    session = await resolveSession(req);
  } catch (error) {
    if (!(error instanceof RefreshUnavailableError)) throw error;
    return { session: null, response: upstreamUnavailableProblem(req, t) };
  }
  if (!session) {
    return { session, response: sessionRequiredProblem(req, t) };
  }

  if (policy.exposureClass === "privileged" && !hasAnyRole(session, policy.requiredRoles)) {
    return { session, response: insufficientRoleProblem(req, t) };
  }

  return { session, response: null };
}

function resolveApiProxyRateKey(
  req: NextRequest,
  policy: ApiProxyRoutePolicy,
  session: SessionData | null,
): string {
  if (!policy.rate) {
    throw new Error(`API proxy route policy has no rate profile: ${policy.targetPath}`);
  }

  const subject = session?.sub ?? clientAddress(req.headers);
  return `${policy.rate.keyPrefix}:${subject}`;
}

async function checkApiProxyRateLimit(
  req: NextRequest,
  policy: ApiProxyRoutePolicy,
  session: SessionData | null,
  t: (key: string) => string,
): Promise<NextResponse | null> {
  if (!policy.rate) return null;

  const result = await checkRate(
    resolveApiProxyRateKey(req, policy, session),
    policy.rate.limit,
    policy.rate.windowSec,
    req.headers,
  );
  if (result.allowed) return null;

  return rateLimitedProblem(req, t, policy.rate.problemType);
}

async function forward(req: NextRequest, params: { path: string[] }): Promise<NextResponse> {
  const t = await getTranslations("server.proxy");
  const pathname = canonicalApiProxyPath(params.path);
  const path = pathname.slice(1);
  const routePolicy = getApiProxyRoutePolicy(req.method, pathname);
  if (!routePolicy) {
    return problem({
      type: "proxy/route-not-allowed",
      title: t("routeNotAllowedTitle"),
      status: 404,
      detail: t("routeNotAllowedDetail"),
      instance: req.nextUrl.pathname,
    }).toResponse() as unknown as NextResponse;
  }
  const exposureGate = await enforceApiProxyExposure(req, routePolicy, t);
  if (exposureGate.response) return exposureGate.response;
  const rateLimitGate = await checkApiProxyRateLimit(req, routePolicy, exposureGate.session, t);
  if (rateLimitGate) return rateLimitGate;

  const api = exposureGate.session ? createMemberApi(exposureGate.session) : createServerApi();
  // SP-Obs T2: X-Request-Id propagation -- 프론트가 보낸 ID 또는 자동 생성.
  // backend Axum middleware 가 동일 ID 를 응답 echo + tracing span 에 attach.
  const requestId = createRequestId(req);

  try {
    const requestInit = await buildProxyRequestOptions(req, requestId);
    const response = await api(path, requestInit);
    const contentType = response.headers.get("content-type") ?? "text/plain";
    // 본문 없는 답(204)에 빈 글을 실으면 응답을 만들 수 없어 아래 catch 가 502 로 바꿔요.
    const body = response.body === null ? null : await readProxyBody(response, contentType);
    // SP-Obs T2: backend echo 받은 X-Request-Id 응답 propagate (debugging UX).
    const responseRequestId = response.headers.get("x-request-id") ?? requestId;
    return new NextResponse(body, {
      status: response.status,
      headers: {
        "content-type": contentType,
        "x-request-id": responseRequestId,
        // An answer to a session is its member's alone: no cache on the way keeps it.
        ...(exposureGate.session ? { "cache-control": "private, no-store" } : {}),
      },
    });
  } catch {
    // 진짜 네트워크/연결 실패만 여기로. 4xx/5xx 는 throwHttpErrors=false 로 위에서 처리.
    return upstreamUnavailableProblem(req, t);
  }
}

function isBinaryProxyResponse(contentType: string): boolean {
  const type = contentType.toLowerCase();
  return type.startsWith("image/") || type.startsWith("application/vnd.mapbox-vector-tile");
}

export async function GET(req: NextRequest, ctx: { params: Promise<{ path: string[] }> }) {
  return forward(req, await ctx.params);
}
export async function POST(req: NextRequest, ctx: { params: Promise<{ path: string[] }> }) {
  return forward(req, await ctx.params);
}
export async function PUT(req: NextRequest, ctx: { params: Promise<{ path: string[] }> }) {
  return forward(req, await ctx.params);
}
export async function PATCH(req: NextRequest, ctx: { params: Promise<{ path: string[] }> }) {
  return forward(req, await ctx.params);
}
export async function DELETE(req: NextRequest, ctx: { params: Promise<{ path: string[] }> }) {
  return forward(req, await ctx.params);
}
