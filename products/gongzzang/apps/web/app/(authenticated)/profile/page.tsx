import { Button } from "@gongzzang/ui";
import type { Route } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";
import { Leave, MyInfo, SignOutEverywhere } from "@/components/members/my-info";
import { API, ROUTES } from "@/lib/routes";
import { requireSession } from "@/lib/session/require-session";

export default async function ProfilePage() {
  const t = await getTranslations("auth.profile");
  await requireSession();

  return (
    <main className="mx-auto flex min-h-full max-w-2xl flex-col gap-6 p-8">
      <h1 className="text-display-sm font-semibold text-ink">{t("title")}</h1>
      <MyInfo />
      <Link href={ROUTES.me.brokerage as Route} className="text-sm text-ink underline">
        {t("brokerageLink")}
      </Link>
      <Link href={ROUTES.consents as Route} className="text-sm text-ink underline">
        {t("consentsLink")}
      </Link>

      <form action={API.auth.logout} method="POST">
        <Button type="submit" variant="secondary">
          {t("logoutButton")}
        </Button>
      </form>
      <SignOutEverywhere />
      <Leave />
    </main>
  );
}
