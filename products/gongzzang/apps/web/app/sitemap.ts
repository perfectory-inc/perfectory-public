import type { MetadataRoute } from "next";
import { ROUTES } from "@/lib/routes";
import { siteOrigin } from "@/lib/site-origin";

export const dynamic = "force-dynamic";

/** The pages anyone can open. A listing or a complex is a panel over these, not a page of its own. */
export default function sitemap(): MetadataRoute.Sitemap {
  return [ROUTES.listings.index, ROUTES.complexes.index].map((path) => ({
    url: `${siteOrigin()}${path}`,
  }));
}
