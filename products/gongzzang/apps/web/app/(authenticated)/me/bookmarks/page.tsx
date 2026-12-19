import { getTranslations } from "next-intl/server";
import { Suspense } from "react";
import { BookmarkList } from "@/components/bookmarks/bookmark-list";
import { PanelRenderer } from "@/components/panels/panel-renderer";

/** `/me/bookmarks` — 관심 매물. 카드를 누르면 지도 화면과 같은 매물 패널이 같은 `?p=` 스택에 열려요. */
export default async function BookmarksPage(): Promise<React.ReactElement> {
  const t = await getTranslations("bookmark.page");

  return (
    <main className="mx-auto max-w-2xl px-4 py-8">
      <header className="mb-6">
        <h1 className="text-2xl font-bold text-[var(--color-ink)]">{t("title")}</h1>
        <p className="mt-2 text-sm text-[var(--color-muted)]">{t("description")}</p>
      </header>
      <BookmarkList />
      <Suspense fallback={null}>
        <PanelRenderer />
      </Suspense>
    </main>
  );
}
