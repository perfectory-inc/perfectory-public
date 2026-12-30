import { env } from "@/lib/env";

/** The site's own public origin: the OIDC redirect comes back to it, so no second setting can disagree. */
export const siteOrigin = () => new URL(env.ZITADEL_REDIRECT_URI).origin;

/** Whether a page of this site sent the write: a browser says where one comes from, and the session's cookie goes along
 *  whoever sends it. */
export const fromOurSite = (req: Request): boolean => req.headers.get("origin") === siteOrigin();
