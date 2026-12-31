// Fixture for tools/semgrep/rules/gongzzang-internal-routes-through-the-route-module.yml (`opengrep scan --test`). Not compiled.
declare const id: string;
declare const base: string;

// ruleid: gongzzang-internal-routes-through-the-route-module
export const home = "/listings";
// ruleid: gongzzang-internal-routes-through-the-route-module
export const one = `/listings/${id}`;
// ruleid: gongzzang-internal-routes-through-the-route-module
export const asked = `/login${id}`;
// ruleid: gongzzang-internal-routes-through-the-route-module
export const signIn = `${base}/api/auth?next=1`;
// ok: gongzzang-internal-routes-through-the-route-module
export const module = "@/lib/listings/platform";
// ok: gongzzang-internal-routes-through-the-route-module
export const other = "/menu";
// ok: gongzzang-internal-routes-through-the-route-module
/* a comment may say "/me" */
