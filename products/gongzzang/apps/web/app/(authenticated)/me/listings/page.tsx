import { Button } from "@gongzzang/ui";
import type { Route } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { MyListings } from "@/components/listings/my-listings";
import { ROUTES } from "@/lib/routes";

/** `/me/listings` — 내 매물: 내가 올린 매물의 가장 새 판을 상태별로, 고치기·검토 요청·닫기. */
export default async function MyListingsPage(): Promise<React.ReactElement> {
  const t = await getTranslations("listingForm.myListings");

  return (
    <main className="mx-auto max-w-2xl px-4 py-8">
      <header className="mb-6 flex items-start justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold text-[var(--color-ink)]">{t("title")}</h1>
          <p className="mt-2 text-sm text-[var(--color-muted)]">{t("description")}</p>
        </div>
        <Button asChild size="sm">
          <Link href={ROUTES.listings.new as Route}>{t("new")}</Link>
        </Button>
      </header>
      <MyListings />
    </main>
  );
}
