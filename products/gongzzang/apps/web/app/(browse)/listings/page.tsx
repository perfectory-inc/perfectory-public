import { ListingsBrowse } from "@/components/earlier-screens";
import { PanelRenderer } from "@/components/panels/panel-renderer";
import { env } from "@/lib/env";

export default function ListingsPage() {
  return (
    <main className="flex h-full flex-col bg-canvas">
      <ListingsBrowse naverMapsClientId={env.NAVER_MAPS_CLIENT_ID} />
      <PanelRenderer />
    </main>
  );
}
