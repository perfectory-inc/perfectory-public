import path from "node:path";
import optimizeLocales from "@react-aria/optimize-locales-plugin";
import type { NextConfig } from "next";

const config: NextConfig = {
  output: "standalone",
  // The repository's root, where the webs' one lock is; unsaid, Next guesses it and each machine lays the server elsewhere.
  outputFileTracingRoot: path.join(import.meta.dirname, "../../.."),
  poweredByHeader: false,
  transpilePackages: ["@perfectory/korean", "@perfectory/ui", "@perfectory/web-session"],
  // 부품의 말은 한국어만 싣는다.
  turbopack: { rules: optimizeLocales.turbopack({ locales: ["ko-KR"] }).rules },
  // What every answer carries; a page's content policy is its own request's (src/proxy.ts).
  headers: async () => [
    {
      source: "/:path*",
      headers: [
        { key: "X-Content-Type-Options", value: "nosniff" },
        { key: "Referrer-Policy", value: "no-referrer" },
      ],
    },
    { source: "/api/:path*", headers: [{ key: "Content-Security-Policy", value: "default-src 'none'; frame-ancestors 'none'" }] },
  ],
};

export default config;
