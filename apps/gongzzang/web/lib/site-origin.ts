import { env } from "@/lib/env";

/** The site's own public origin: the OIDC redirect comes back to it, so no second setting can disagree. */
export const siteOrigin = () => new URL(env.ZITADEL_REDIRECT_URI).origin;
