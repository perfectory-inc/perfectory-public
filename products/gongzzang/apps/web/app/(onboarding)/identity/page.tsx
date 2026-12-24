import type { Route } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";
import { IdentityGate } from "@/components/members/identity-gate";
import { IdentityRecordForm } from "@/components/members/identity-record-form";
import { LogOut } from "@/components/members/log-out";
import { fetchServerMembership } from "@/lib/members/membership-server";
import { ROUTES } from "@/lib/routes";
import { requireSession } from "@/lib/session/require-session";

/** `/identity` — 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)이 한 번 본인인증해요. 아니면 갈 곳으로 보내요. */
export default async function IdentityPage(): Promise<React.ReactElement> {
  const membership = await fetchServerMembership(await requireSession());
  if (!membership.member) {
    redirect(ROUTES.signUp as Route);
  }
  if (membership.identity_verified) {
    redirect(
      (membership.terms.required.length > 0 ? ROUTES.consents : ROUTES.listings.index) as Route,
    );
  }
  const ready = membership.terms.identity_ready;
  const t = await getTranslations("identity.record");
  return (
    <>
      <header className="mb-6">
        <h1 className="text-2xl font-bold text-ink">{t("title")}</h1>
        <p className="mt-2 text-sm text-muted">{t("description")}</p>
      </header>
      <IdentityGate ready={ready}>
        <IdentityRecordForm />
      </IdentityGate>
      <LogOut note={!ready} />
    </>
  );
}
