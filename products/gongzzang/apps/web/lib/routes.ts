// apps/web/lib/routes.ts
//
// Internal app routes / API paths SSOT. 모든 router push / form action / fetch
// 가 본 const 를 참조하여 *문자열 hardcode 0*.
//
// 사용처:
// - <Link href={ROUTES.notifications}>
// - <form action={API.auth.login}>
// - ky.create({ prefixUrl: API.proxy.base })
// - router.push(ROUTES.listings.detail(id))
//
// 외부 URL (Naver Maps SDK / V-World source link 등) 은 본 파일 *외부* 에 별도
// 정의 (도메인 의존).

const API_PROXY_BASE = "/api/proxy";

/** Internal page routes (사용자 navigate target). */
export const ROUTES = {
  home: "/",
  login: "/login",
  /** 가입: 약관, 본인인증, 이메일과 비밀번호 (`(public)/login/join/page.tsx`). */
  loginJoin: "/login/join",
  /** 본인인증으로 이메일을 찾고 이메일·비밀번호를 다시 정하기 (`(public)/login/password/page.tsx`). */
  loginPassword: "/login/password",
  forbidden: "/forbidden",
  /** 한 주소에서 요청이 너무 많을 때 (`(public)/busy/page.tsx`, `proxy.ts` 가 보내요). */
  busy: "/busy",
  /** 소셜로 들어온 사람의 가입: 로그인했지만 회원이 아니면 약관에 동의하고 가입해요 (`(onboarding)/sign-up/page.tsx`). */
  signUp: "/sign-up",
  /** 중대한 변경으로 다시 묻는 약관 (`(onboarding)/consents/page.tsx`). */
  consents: "/consents",
  /** 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)의 한 번뿐인 본인인증 (`(onboarding)/identity/page.tsx`). */
  identity: "/identity",
  /** 탈퇴한 회원이 본인인증하고 돌아와요 (`(onboarding)/come-back/page.tsx`). */
  comeBack: "/come-back",
  /** 본인인증 창이 끝나고 돌아오는 화면 (`(onboarding)/identity-return/page.tsx`): 거래 번호를 연 화면에 알리고 닫혀요. */
  identityReturn: "/identity-return",
  /** `/profile` (top-level route — `(authenticated)/profile/page.tsx`). M3 cutover
   * 후 `/me/profile` 로 이동 가능하나 현재는 legacy 위치. */
  profile: "/profile",
  listings: {
    index: "/listings",
    new: "/listings/new",
    detail: (id: string) => `/listings/${id}` as const,
    edit: (id: string) => `/listings/${id}/edit` as const,
    /** The same screen with its review request open. */
    submit: (id: string) => `/listings/${id}/edit?submit` as const,
  },
  /** 산업단지 목록·검색 (`(authenticated)/complexes/page.tsx`). 단지 상세는 경로가 아니라
   * 패널 스택(`?p=complex:<lakehouse id>.summary`)이라 detail 자리가 없다. */
  complexes: {
    index: "/complexes",
  },
  /** 사무소 초대 링크 (`(authenticated)/invite/[code]/page.tsx`): 열면 그 사무소에 합류해요. */
  invite: (code: string) => `/invite/${encodeURIComponent(code)}` as const,
  me: {
    notifications: "/me/notifications",
    bookmarks: "/me/bookmarks",
    /** 중개사·사업자 인증, 내 신청과 소속 (`(authenticated)/me/brokerage/page.tsx`). */
    brokerage: "/me/brokerage",
    /** 내 매물 (`(authenticated)/me/listings/page.tsx`): 상태별, 고치기·검토 요청·닫기. */
    listings: "/me/listings",
  },
} as const;

/** Internal API routes (fetch target). */
export const API = {
  auth: {
    login: "/api/auth/login",
    logout: "/api/auth/logout",
    /** 모든 기기에서 로그아웃. */
    logoutEverywhere: "/api/auth/logout/everywhere",
    callback: "/api/auth/callback",
    refresh: "/api/auth/refresh",
    /** 탈퇴. */
    withdraw: "/api/auth/withdraw",
    /** 우리 로그인 화면의 이메일(아이디)·비밀번호 제출. */
    signIn: "/api/auth/sign-in",
    /** 소셜 로그인 시작. */
    signInIdp: "/api/auth/sign-in/idp",
    /** 소셜 로그인 기관에서 돌아오는 곳. */
    signInIdpDone: "/api/auth/sign-in/idp/done",
    /** 로그인하지 않은 사람의 본인인증 시작. */
    identity: "/api/auth/sign-in/identity",
    /** 본인인증을 끝내고 계정 찾기(가입). */
    identityFinish: "/api/auth/sign-in/identity/finish",
    /** 로그인할 이메일과 비밀번호 정하기. */
    passwordNew: "/api/auth/sign-in/password/new",
  },
  proxy: {
    base: API_PROXY_BASE,
    listings: `${API_PROXY_BASE}/listings`,
  },
} as const;

/** Auth prefix — proxy.ts 의 internal-only path 분류용. */
export const AUTH_PATH_PREFIX = "/api/auth";
