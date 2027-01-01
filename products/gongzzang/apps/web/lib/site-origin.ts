import { env } from "@/lib/env";

/** The site's own public origin: the OIDC redirect comes back to it, so no second setting can disagree. */
export const siteOrigin = () => new URL(env.ZITADEL_REDIRECT_URI).origin;

/** Whether a page of this site sent it, by the two headers no page can make up. A browser from before the first says only
 *  the second. */
export const fromOurSite = ({ headers }: Request): boolean =>
  headers.get("sec-fetch-site") === "same-origin" || headers.get("origin") === siteOrigin();
