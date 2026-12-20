/**
 * `/listings/new` — 매물 등록 페이지.
 *
 * `proxy.ts` 는 로그인만 묻는다. 중개사무소 소속은 회원 서비스가 답하고, 쓰기 API 가
 * 소속 없는 회원을 거절한다(토큰 역할이 아니다). 이 페이지는 폼만 그린다.
 */

import type { Route } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";
import { ListingForm } from "@/components/listings/listing-form";
import { ROUTES } from "@/lib/routes";

export default async function NewListingPage(): Promise<React.ReactElement> {
  const t = await getTranslations("listingForm.page");

  return (
    <main className="mx-auto max-w-3xl px-4 py-10">
      <header className="mb-6">
        <h1 className="text-2xl font-bold text-[var(--color-ink)]">{t("title")}</h1>
        <p className="mt-2 text-sm text-[var(--color-muted)]">{t("description")}</p>
        <Link href={ROUTES.me.brokerage as Route} className="mt-1 inline-block text-sm underline">
          {t("brokerageLink")}
        </Link>
      </header>
      <ListingForm />
    </main>
  );
}
