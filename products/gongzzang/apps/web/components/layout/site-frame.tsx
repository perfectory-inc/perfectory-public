import type { Route } from "next";
import Link from "next/link";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";
import { MemberMenu } from "@/components/layout/member-menu";
import { NotificationBell } from "@/components/notifications/notification-bell";
import { fetchServerMembership } from "@/lib/members/membership-server";
import { API, ROUTES } from "@/lib/routes";
import { SignedInProvider } from "@/lib/session/signed-in";
import type { SessionData } from "@/lib/session/store";

// cast: typed route generation (next build) 전 단계에서도 타입 오류 없이 redirect 가능
const SIGN_UP_ROUTE = ROUTES.signUp as Route;
const CONSENTS_ROUTE = ROUTES.consents as Route;
const IDENTITY_ROUTE = ROUTES.identity as Route;
const LISTINGS_ROUTE = ROUTES.listings.index as Route;
const COMPLEXES_ROUTE = ROUTES.complexes.index as Route;
const BOOKMARKS_ROUTE = ROUTES.me.bookmarks as Route;
const MY_LISTINGS_ROUTE = ROUTES.me.listings as Route;
const PROFILE_ROUTE = ROUTES.profile as Route;
const LOGIN_ROUTE = ROUTES.login as Route;

/** A link is as tall as the header, so all of it can be pressed. */
const LINK = "flex h-11 min-w-11 items-center text-body-sm";
const MENU_LINK = `${LINK} text-muted max-md:w-full max-md:px-4`;

/**
 * The site's frame: its header and one viewport. A signed-in visitor (`session`) is guided to finish joining and sees
 * a member's menu and notifications; a visitor who is not (`null`, on the pages anyone browses) sees the way to sign in.
 */
export async function SiteFrame({
  session,
  children,
}: {
  readonly session: SessionData | null;
  readonly children: React.ReactNode;
}): Promise<React.ReactElement> {
  const t = await getTranslations("common");
  const tProfile = await getTranslations("auth.profile");
  if (session) {
    // The API refuses a non-member on every call (403), so this is a guide to sign-up, not the guard: when the
    // API cannot answer, the page shows its own errors instead of a sign-up that could not complete either.
    const membership = await fetchServerMembership(session).catch(() => null);
    if (membership && !membership.member) {
      redirect(SIGN_UP_ROUTE);
    }
    // One person is one member: a member imported from the old Gongzzang without a CI verifies once.
    if (membership && !membership.identity_verified) {
      redirect(IDENTITY_ROUTE);
    }
    // Only joining's required versions are asked at sign-in; another action's are asked when it is taken.
    if (membership && membership.terms.required.length > 0) {
      redirect(CONSENTS_ROUTE);
    }
  }
  return (
    <SignedInProvider signedIn={session !== null}>
      {/* One viewport: the header and the page share it, so a page that fills its height (the maps) does
          not run a header's height past the screen and grow a second, page-level scrollbar. */}
      <div className="flex h-dvh flex-col">
        <header className="flex shrink-0 items-center justify-between gap-x-5 border-b border-hairline px-4">
          <nav className="flex items-center gap-5" aria-label={t("nav.label")}>
            <Link href={LISTINGS_ROUTE} className={`${LINK} font-medium text-ink`}>
              {t("brandName")}
            </Link>
            <Link href={LISTINGS_ROUTE} className={`${LINK} text-muted`}>
              {t("nav.listings")}
            </Link>
            <Link href={COMPLEXES_ROUTE} className={`${LINK} text-muted`}>
              {t("nav.complexes")}
            </Link>
          </nav>
          {session ? (
            <div className="flex items-center md:gap-3">
              <NotificationBell />
              <MemberMenu>
                <Link href={BOOKMARKS_ROUTE} className={MENU_LINK}>
                  {t("nav.bookmarks")}
                </Link>
                <Link href={MY_LISTINGS_ROUTE} className={MENU_LINK}>
                  {t("nav.myListings")}
                </Link>
                <Link href={PROFILE_ROUTE} className={MENU_LINK}>
                  {tProfile("title")}
                </Link>
                <form action={API.auth.logout} method="POST">
                  <button type="submit" className={MENU_LINK}>
                    {tProfile("logoutButton")}
                  </button>
                </form>
              </MemberMenu>
            </div>
          ) : (
            <Link href={LOGIN_ROUTE} className={`${LINK} font-medium text-ink`}>
              {t("nav.login")}
            </Link>
          )}
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto">{children}</div>
      </div>
    </SignedInProvider>
  );
}
