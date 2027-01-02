import type { MetadataRoute } from "next";
import { ROUTES } from "@/lib/routes";
import { siteOrigin } from "@/lib/site-origin";

export const dynamic = "force-dynamic";

/** The page anyone can open. The listings' own addresses are not told to search engines. */
export default function sitemap(): MetadataRoute.Sitemap {
  return [{ url: `${siteOrigin()}${ROUTES.listings.index}` }];
}
