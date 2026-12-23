import { getTranslations } from "next-intl/server";
import { BrowseHeader } from "@/components/layout/browse-header";
import { ListingsBrowse } from "@/components/listings/listings-browse";
import { SearchBar } from "@/components/listings/search-bar";
import { PanelRenderer } from "@/components/panels/panel-renderer";
import { env } from "@/lib/env";

export default async function ListingsPage() {
  const t = await getTranslations("listings.page");

  return (
    <main className="flex h-full flex-col bg-canvas">
      <BrowseHeader title={t("title")}>
        <SearchBar />
      </BrowseHeader>
      <ListingsBrowse naverMapsClientId={env.NAVER_MAPS_CLIENT_ID} />
      <PanelRenderer />
    </main>
  );
}
