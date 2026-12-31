import path from "node:path";
import optimizeLocales from "@react-aria/optimize-locales-plugin";
import type { NextConfig } from "next";
import createNextIntlPlugin from "next-intl/plugin";
import { CHECK_HOST } from "./lib/check-host";
import { ROUTES } from "./lib/routes";

const withNextIntl = createNextIntlPlugin({
  requestConfig: "./i18n.ts",
  // 글의 `{count, plural, …}` 를 지을 때 미리 풀어요. 푸는 코드(압축 9KB)가 모든 화면에서 빠져요.
  experimental: {
    messages: {
      path: ["./lib/i18n", "./features/parcel/facts"],
      format: "json",
      locales: ["ko"],
      precompile: true,
    },
  },
});

const baseHeaders = [
  { key: "X-Frame-Options", value: "DENY" },
  { key: "X-Content-Type-Options", value: "nosniff" },
  { key: "Referrer-Policy", value: "strict-origin-when-cross-origin" },
  { key: "Permissions-Policy", value: "camera=(), microphone=(), geolocation=(self)" },
];

// HSTS preload 는 production 전용 — dev HTTP localhost 에 적용 시 Chrome 이 2년간
// HSTS 캐시에 등록되어 개발자가 manually clear 하기 전까지 plain HTTP 차단됨.
const productionHeaders = [
  ...baseHeaders,
  { key: "Strict-Transport-Security", value: "max-age=63072000; includeSubDomains; preload" },
];

const nextConfig: NextConfig = {
  // The AWS image runs Next's own server from the traced output (apps/web/Dockerfile).
  output: "standalone",
  // 작업 공간의 뿌리 = 저장소의 뿌리(잠금 파일이 거기 하나). 안 적으면 기계마다 짐작이 달라 실행 묶음의 자리가 바뀐다.
  outputFileTracingRoot: path.join(__dirname, "../../../.."),
  // Naver Maps gl 이 React Strict Mode 의 이중 마운트와 호환 안 됨 (지도 이중 렌더링).
  reactStrictMode: false,
  transpilePackages: [
    "@perfectory/korean",
    "@perfectory/platform",
    "@perfectory/ui",
    "@perfectory/web-session",
  ],
  typedRoutes: true,
  // 인터넷이 끊긴 사이에 누른 메뉴가 화면을 통째로 브라우저의 오류로 바꾸지 않고, 이어지면 열려요.
  experimental: { useOffline: true },
  // 부품의 말은 한국어만 실어요. 안 적으면 서른네 언어의 번역이 모든 화면에 실려요.
  turbopack: { rules: optimizeLocales.turbopack({ locales: ["ko-KR"] }).rules },
  // 옮긴 화면의 옛 주소. 이미 보낸 알림과 저장한 주소가 가리켜요.
  async redirects() {
    return [
      { source: "/profile", destination: ROUTES.me.index, permanent: true },
      { source: "/me/brokerage", destination: ROUTES.me.business, permanent: true },
      {
        source: "/listings/:id/edit",
        has: [{ type: "query", key: "submit" }],
        destination: ROUTES.me.listingPapers(":id"),
        permanent: true,
      },
      { source: "/listings/:id/edit", destination: ROUTES.me.listing(":id"), permanent: true },
      {
        source: ROUTES.complexes.index,
        destination: `${ROUTES.listings.index}?layer=complex`,
        permanent: true,
      },
    ];
  },
  async headers() {
    const headers = process.env.NODE_ENV === "production" ? productionHeaders : baseHeaders;
    return [
      { source: "/(.*)", headers },
      {
        // 글꼴은 바뀌지 않아요. 새 글꼴은 새 폴더로 넣어요: 안 그러면 한 해 동안 옛것이 보여요.
        source: "/fonts/:path*",
        headers: [{ key: "Cache-Control", value: "public, max-age=31536000, immutable" }],
      },
      {
        source: "/(.*)",
        has: [{ type: "host", value: CHECK_HOST.replaceAll(".", "\\.") }],
        headers: [{ key: "X-Robots-Tag", value: "noindex" }],
      },
    ];
  },
};

export default withNextIntl(nextConfig);
