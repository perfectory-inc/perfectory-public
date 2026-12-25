import { ListingsBrowse } from "@/components/earlier-screens";
import { env } from "@/lib/env";
import { OpenBoard } from "@/screens/find/open-board";

export default function ListingsPage() {
  return (
    <OpenBoard
      behind={
        <div className="flex h-full flex-col bg-canvas">
          <ListingsBrowse naverMapsClientId={env.NAVER_MAPS_CLIENT_ID} />
        </div>
      }
    />
  );
}
