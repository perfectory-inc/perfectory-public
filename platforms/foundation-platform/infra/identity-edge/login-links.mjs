// The links Zitadel mails, sent on to the login page people use (contract identity.mail_links).
//
// Zitadel writes the address of its old login page (/ui/login, closed at the edge) into the mails an administrator sends
// from its console, unless the whole instance is set to Login V2, which would take the member app off its own pages
// (login_v2.required replaces every app's login address: zitadel v4.21.0 internal/query/oidc_client.go). The one-time code
// in the link is the same for both pages, so only the address changes here. Any other old path stays closed.

const LINKS = {
  "/user/invite": { page: "/verify", more: { invite: "true" } },
  "/password/init": { page: "/password/set" },
  "/mail/verification": { page: "/verify" },
  "/login/passwordless/init": { page: "/passkey/set" },
};
const NAMES = { userID: "userId", code: "code", codeID: "codeId", orgID: "organization" };
const OLD = "/ui/login";
const NEW = "/ui/v2/login";

export default {
  async fetch(request) {
    const url = new URL(request.url);
    const link = url.pathname.startsWith(OLD) && Object.hasOwn(LINKS, url.pathname.slice(OLD.length)) && LINKS[url.pathname.slice(OLD.length)];
    if (!link || !["GET", "HEAD"].includes(request.method)) return new Response(null, { status: 404 });
    const query = new URLSearchParams(link.more);
    for (const [old, name] of Object.entries(NAMES)) if (url.searchParams.get(old)) query.set(name, url.searchParams.get(old));
    // The address holds a one-time code: no cache keeps it and no page is told it.
    return new Response(null, { status: 302, headers: {
      Location: `${NEW}${link.page}?${query}`, "Cache-Control": "no-store", "Referrer-Policy": "no-referrer" } });
  },
};
