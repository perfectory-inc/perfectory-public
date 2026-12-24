import type { Route } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";
import { IdentityGate } from "@/components/members/identity-gate";
import { LogOut } from "@/components/members/log-out";
import { SignUpForm } from "@/components/members/sign-up-form";
import { fetchServerMembership } from "@/lib/members/membership-server";
import { ROUTES } from "@/lib/routes";
import { requireSession } from "@/lib/session/require-session";

/** `/sign-up` — 로그인했지만 아직 회원이 아니면 가입의 약관에 동의하고 가입해요. 회원이면 앱으로 보내요. */
export default async function SignUpPage(): Promise<React.ReactElement> {
  const membership = await fetchServerMembership(await requireSession());
  if (membership.member) {
    redirect(
      (!membership.identity_verified
        ? ROUTES.identity
        : membership.terms.required.length > 0
          ? ROUTES.consents
          : ROUTES.listings.index) as Route,
    );
  }
  const ready = membership.terms.identity_ready;
  const t = await getTranslations("membership.signUp");
  return (
    <>
      <header className="mb-6">
        <h1 className="text-2xl font-bold text-ink">{t("title")}</h1>
        <p className="mt-2 text-sm text-muted">{t("description")}</p>
      </header>
      <IdentityGate ready={ready}>
        <SignUpForm terms={membership.terms} />
      </IdentityGate>
      <LogOut note={!ready} />
    </>
  );
}
