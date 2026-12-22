import type { MetadataRoute } from "next";
import { siteOrigin } from "@/lib/site-origin";

// Per request: the build has no real origin. Until launch Cloudflare Access answers every path, this one too, so no
// search engine reads the site (scale-ledger S85).
export const dynamic = "force-dynamic";

export default function robots(): MetadataRoute.Robots {
  return {
    rules: { userAgent: "*", allow: "/", disallow: "/api/" },
    sitemap: `${siteOrigin()}/sitemap.xml`,
  };
}
