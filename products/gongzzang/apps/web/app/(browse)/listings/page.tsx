import { Separator } from "@gongzzang/ui";
import { getTranslations } from "next-intl/server";
import { ListingsBrowse } from "@/components/listings/listings-browse";
import { SearchBar } from "@/components/listings/search-bar";
import { PanelRenderer } from "@/components/panels/panel-renderer";
import { env } from "@/lib/env";

export default async function ListingsPage() {
  const t = await getTranslations("listings.page");

  return (
    <main className="flex h-full flex-col bg-canvas">
      <header className="flex items-center justify-between gap-6 px-6 py-4">
        <h1 className="whitespace-nowrap text-title-lg font-semibold text-ink">{t("title")}</h1>
        <div className="max-w-md flex-1">
          <SearchBar />
        </div>
      </header>
      <Separator />
      <ListingsBrowse naverMapsClientId={env.NAVER_MAPS_CLIENT_ID} />
      {/* SP10: PanelRenderer 는 fixed overlay — single mount. xl 에서 우측 840px,
          그 외 viewport 는 fixed inset-0 fullscreen. */}
      <PanelRenderer />
    </main>
  );
}
