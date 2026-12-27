import type { MetadataRoute } from "next";
import { CHECK_HOST } from "@/lib/check-host";
import { siteOrigin } from "@/lib/site-origin";

// Per request: the build has no real origin.
export const dynamic = "force-dynamic";

export default function robots(): MetadataRoute.Robots {
  const origin = siteOrigin();
  // An engine kept out of an address never reads its noindex (next.config.ts), and may list it by a link alone.
  if (new URL(origin).hostname === CHECK_HOST) return { rules: { userAgent: "*", allow: "/" } };
  return {
    rules: { userAgent: "*", allow: "/", disallow: "/api/" },
    sitemap: `${origin}/sitemap.xml`,
  };
}
