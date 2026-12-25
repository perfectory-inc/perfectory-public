/**
 * `/listings/{id}/edit` — 매물 고치기: 소유자·사무소 소속만 그 매물의 가장 새 판을 읽는다(플랫폼이 판단).
 */

import { getTranslations } from "next-intl/server";
import { EditListing } from "@/components/listings/edit-listing";

interface PageProps {
  params: Promise<{ id: string }>;
  searchParams: Promise<{ submit?: string }>;
}

export default async function EditListingPage({
  params,
  searchParams,
}: PageProps): Promise<React.ReactElement> {
  const { id } = await params;
  const { submit } = await searchParams;
  const t = await getTranslations("listingForm.editPage");

  return (
    <main className="mx-auto max-w-3xl px-4 py-10">
      <header className="mb-6">
        <h1 className="text-2xl font-bold text-ink">{t("title")}</h1>
        <p className="mt-2 text-sm text-muted">{t("description")}</p>
      </header>
      <EditListing id={id} submitting={submit !== undefined} />
    </main>
  );
}
