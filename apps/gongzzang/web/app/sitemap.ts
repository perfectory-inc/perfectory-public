import type { MetadataRoute } from "next";
import { ROUTES } from "@/lib/routes";
import { siteOrigin } from "@/lib/site-origin";

export const dynamic = "force-dynamic";

/** The page anyone can open. A listing or a complex is a panel over it, not a page of its own. */
export default function sitemap(): MetadataRoute.Sitemap {
  return [{ url: `${siteOrigin()}${ROUTES.listings.index}` }];
}
