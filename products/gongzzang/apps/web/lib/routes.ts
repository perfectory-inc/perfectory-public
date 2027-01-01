// apps/web/lib/routes.ts
//
// Internal app routes / API paths SSOT. 모든 router push / form action / fetch
// 가 본 const 를 참조하여 *문자열 hardcode 0*.
//
// 사용처:
// - <Link href={ROUTES.notifications}>
// - <form action={API.auth.login}>
// - router.push(ROUTES.listings.detail(id))
//
// 외부 URL (Naver Maps SDK / V-World source link 등) 은 본 파일 *외부* 에 별도
// 정의 (도메인 의존).

/** 초대 링크들의 앞. `proxy.ts` 가 로그인 없이 열어요. */
export const INVITE_PATH_PREFIX = "/invite";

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
  /** 가입의 필수 약관이 중대하게 바뀌었을 때 다시 묻는 화면 (`(onboarding)/consents/page.tsx`). */
  consents: "/consents",
  /** 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)의 한 번뿐인 본인인증 (`(onboarding)/identity/page.tsx`). */
  identity: "/identity",
  /** 탈퇴한 회원이 본인인증하고 돌아와요 (`(onboarding)/come-back/page.tsx`). */
  comeBack: "/come-back",
  /** 본인인증 창이 끝나고 돌아오는 화면 (`(onboarding)/identity-return/page.tsx`): 거래 번호를 연 화면에 알리고 닫혀요. */
  identityReturn: "/identity-return",
  listings: {
    index: "/listings",
    new: "/listings/new",
    /** 새로 올려서 그 매수 의뢰에 제안해요. */
    newForLead: (lead: string) => `/listings/new?lead=${lead}` as const,
    detail: (id: string) => `/listings/${id}` as const,
  },
  /** 산업단지 목록의 옛 주소. 지금은 지도의 목록이에요 (`next.config.ts` 가 보내요). */
  complexes: {
    index: "/complexes",
  },
  /** 사무소 초대 링크 (`(onboarding)/invite/[code]/page.tsx`): 로그인하지 않아도 열려요. */
  invite: (code: string) => `${INVITE_PATH_PREFIX}/${encodeURIComponent(code)}` as const,
  /** 로그인해야 보는 메뉴를 로그인하지 않고 연 자리 (`proxy.ts` 가 주소는 그대로 두고 이 화면을 보여요). */
  me: {
    /** 내 정보. 둘째 판은 이 아래의 주소예요 (`(authenticated)/me/(mine)`). */
    index: "/me",
    terms: "/me/terms",
    leave: "/me/leave",
    notifications: "/me/notifications",
    bookmarks: "/me/bookmarks",
    /** 사업자 인증. 소속이 있으면 그 소속으로 가요 (`(authenticated)/me/business/page.tsx`). */
    business: "/me/business",
    /** 이미 사업자로 인증한 회원이 다른 사업자도 인증해요. */
    anotherBusiness: "/me/business?more",
    /** 내 소속 하나. */
    organization: (id: string) => `/me/business/${id}` as const,
    /** 대표가 그 사무소로 부르고, 사람의 직위를 정해요. */
    organizationInvite: (id: string) => `/me/business/${id}/invite` as const,
    organizationPerson: (id: string, member: string) =>
      `/me/business/${id}/people/${member}` as const,
    /** 휴대폰의 「팔기」 첫 화면. */
    sell: "/me/sell",
    /** 내 매물. 매물 하나는 그 옆의 판이에요 (`(authenticated)/me/listings`). */
    listings: "/me/listings",
    listing: (id: string) => `/me/listings/${id}` as const,
    /** 그 매물의 물음 하나를 고쳐요. */
    listingEdit: (id: string, step: string) => `/me/listings/${id}?edit=${step}` as const,
    /** 직거래 매물의 소유 확인 서류. */
    listingPapers: (id: string) => `/me/listings/${id}?papers` as const,
    /** 대표가 매물을 맡을 사람을 바꿔요: 하나와 여럿. */
    listingHandOver: (id: string) => `/me/listings/${id}?hand-over` as const,
    listingsHandOver: "/me/listings/hand-over",
    /** 사무소의 매물 여럿에 「아직 내놓고 계신가요?」를 한 번에 답해요. */
    listingsAnswer: "/me/listings/answer",
    /** 연락: 대화와 내 의뢰. 하나는 그 옆의 판이에요 (`(authenticated)/me/contact`). */
    contact: "/me/contact",
    deals: "/me/contact?see=deal",
    talk: (id: string) => `/me/contact/${id}` as const,
    /** 그 매물에 처음 글을 보내요. 나누던 대화가 있으면 그리로 가요. */
    newTalk: (listing: string) => `/me/contact/new?listing=${listing}` as const,
    deal: (id: string) => `/me/contact/deal/${id}` as const,
    /** 공장 찾기 도움받기. `edit` 은 고칠 의뢰, `like` 는 조건을 가져올 끝난 의뢰예요. */
    help: "/me/help",
    /** 중개 맡기기(팔기). `listing` 은 맡길 내 매물이에요. */
    agent: "/me/agent",
    agentFor: (listing: string) => `/me/agent?listing=${listing}` as const,
    /** 사무소가 받은 매수 의뢰와 활동지역 (`(authenticated)/me/leads`). */
    leads: "/me/leads",
    lead: (id: string) => `/me/leads/${id}` as const,
    leadProposal: (id: string) => `/me/leads/${id}?propose` as const,
    leadAreas: "/me/leads/areas",
  },
} as const;

/** Internal API routes (fetch target). */
export const API = {
  auth: {
    login: "/api/auth/login",
    logout: "/api/auth/logout",
    /** 모든 기기에서 로그아웃. */
    logoutEverywhere: "/api/auth/logout/everywhere",
    /** 내가 로그인해 있는 브라우저들과 하나씩 로그아웃. */
    browsers: "/api/auth/browsers",
    callback: "/api/auth/callback",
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
    /** 본인인증을 끝내고 계정 찾기. */
    identityFinish: "/api/auth/sign-in/identity/finish",
    /** 가입하는 사람의 본인인증 시작과 끝. 앞문이 가입만 닫을 수 있게 제 주소예요 (`infra/cdn` 의 `closing.acts`). */
    signUpIdentity: "/api/auth/sign-up/identity",
    signUpIdentityFinish: "/api/auth/sign-up/identity/finish",
    /** 로그인할 이메일과 비밀번호 정하기. */
    passwordNew: "/api/auth/sign-in/password/new",
  },
  /** 화면에서 난 고장을 브라우저가 알려요 (`lib/faults.ts`). */
  faults: "/api/faults",
} as const;

/** Auth prefix — proxy.ts 의 internal-only path 분류용. */
export const AUTH_PATH_PREFIX = "/api/auth";
